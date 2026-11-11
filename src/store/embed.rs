use super::Store;
use super::collection::{
    CollectionInput, bump_generation, get_collection, put_collection, try_get_collection,
    validate_code,
};
use super::record::{
    ItemError, MAX_BATCH, MAX_TEXT_BYTES, PutItem, delete_prefix, put_records, validate_key,
};
use super::shard::{list_shards, refresh_shard};
use crate::utils::db::{as_i64, as_string, in_list, quote};
use crate::utils::error::{KvError, Result};
use crate::utils::hex;
use crate::utils::text_hash::sha256_hex;
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Debug, Clone, Serialize)]
pub struct EmbedResult {
    pub processed: usize,
    pub skipped: usize,
    pub failed: usize,
    pub model: String,
    pub dim: i64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct UpsertResult {
    pub collection: String,
    pub id: String,
    pub deleted: usize,
    pub written: usize,
    pub skipped: usize,
    pub failed: usize,
    pub errors: Vec<ItemError>,
    pub model: String,
    pub dim: i64,
    pub elapsed_ms: u64,
}

struct Pending {
    key: String,
    text: String,
    path: String,
}

pub fn embed_records(
    store: &Store,
    collection_code: &str,
    keys: Option<&[String]>,
    limit: Option<usize>,
    offset: Option<usize>,
    force: bool,
) -> Result<EmbedResult> {
    let started = Instant::now();
    store.ensure_schema()?;
    validate_code(collection_code)?;
    let collection = get_collection(store, collection_code)?;
    if collection.state != 0 {
        return Err(KvError::readonly_collection(&collection.code));
    }
    if collection.model != store.embedder().model()
        || collection.dim != store.embedder().dim() as i64
    {
        return Err(KvError::invalid_collection(format!(
            "collection model/dim does not match embedder for {}",
            collection.code
        )));
    }
    if let Some(keys) = keys {
        for key in keys {
            validate_key(key)?;
        }
    }

    let key_filter = keys
        .filter(|keys| !keys.is_empty())
        .map(|keys| format!(" AND key IN ({})", in_list(keys)))
        .unwrap_or_default();

    let mut pending = Vec::new();
    let mut total = 0usize;
    for shard in list_shards(store, &collection.code, false)? {
        let rows = store.query(
            &shard.path,
            &format!(
                "SELECT key, text, text_hash, CASE WHEN vector IS NULL THEN 0 ELSE 1 END AS has_vector
                 FROM kv_record WHERE text != ''{key_filter} ORDER BY key"
            ),
        )?;
        for row in &rows {
            total += 1;
            let text = as_string(row, "text");
            let old_hash = as_string(row, "text_hash");
            let has_vector = as_i64(row, "has_vector") == 1;
            let hash = sha256_hex(&text);
            if force || !has_vector || old_hash != hash {
                pending.push(Pending {
                    key: as_string(row, "key"),
                    text,
                    path: shard.path.clone(),
                });
            }
        }
    }

    let offset = offset.unwrap_or(0);
    let skipped = total.saturating_sub(pending.len());
    if offset >= pending.len() {
        return Ok(EmbedResult {
            processed: 0,
            skipped,
            failed: 0,
            model: store.embedder().model().to_string(),
            dim: collection.dim,
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
    }
    pending.drain(0..offset);
    if let Some(limit) = limit {
        if limit > 0 {
            pending.truncate(limit);
        }
    }

    let mut processed = 0usize;
    let mut failed = 0usize;
    let mut touched: HashMap<String, super::Shard> = HashMap::new();
    let mut first_error: Option<KvError> = None;

    for item in pending {
        let vector = match store.embedder().embed(&item.text) {
            Ok(vector) => match hex::normalize(vector) {
                Ok(vector) if vector.len() as i64 == collection.dim => vector,
                Ok(vector) => {
                    failed += 1;
                    first_error.get_or_insert_with(|| {
                        KvError::invalid_vector(format!(
                            "embedding dimension mismatch: expected {}, got {}",
                            collection.dim,
                            vector.len()
                        ))
                    });
                    continue;
                }
                Err(err) => {
                    failed += 1;
                    first_error.get_or_insert(err);
                    continue;
                }
            },
            Err(err) => {
                failed += 1;
                first_error.get_or_insert_with(|| KvError::embedding(format!("{err:#}")));
                continue;
            }
        };
        let hash = sha256_hex(&item.text);
        let sql = format!(
            "UPDATE kv_record SET dim = {}, vector = X'{}', text_hash = {}, updated_at = CURRENT_TIMESTAMP
             WHERE key = {}",
            collection.dim,
            hex::encode(&vector),
            quote(&hash),
            quote(&item.key)
        );
        match store.execute(&item.path, &sql) {
            Ok(()) => {
                processed += 1;
                if let Some(shard) = list_shards(store, &collection.code, false)?
                    .into_iter()
                    .find(|shard| shard.path == item.path)
                {
                    touched.insert(item.path.clone(), shard);
                }
            }
            Err(err) => {
                failed += 1;
                first_error.get_or_insert(err);
            }
        }
    }

    for shard in touched.values() {
        let _ = refresh_shard(store, shard);
    }
    if processed > 0 {
        bump_generation(store, &collection.code)?;
    }

    if processed == 0 && failed > 0 {
        if let Some(err) = first_error {
            return Err(err);
        }
    }

    Ok(EmbedResult {
        processed,
        skipped,
        failed,
        model: store.embedder().model().to_string(),
        dim: collection.dim,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn embedding_workers(text_count: usize) -> usize {
    crate::utils::embedding::worker_count()
        .min(text_count)
        .max(1)
}

fn embed_texts_parallel(store: &Store, texts: &[String], dim: i64) -> Result<Vec<Vec<f32>>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let workers = embedding_workers(texts.len());
    let chunk_size = texts.len().div_ceil(workers);
    let results: Mutex<Vec<Option<anyhow::Result<Vec<f32>>>>> =
        Mutex::new((0..texts.len()).map(|_| None).collect());
    let embedder = store.embedder();

    std::thread::scope(|scope| {
        for (chunk_index, chunk) in texts.chunks(chunk_size).enumerate() {
            let results = &results;
            scope.spawn(move || {
                let offset = chunk_index * chunk_size;
                for (index, text) in chunk.iter().enumerate() {
                    let vector = embedder.embed(text);
                    results.lock().unwrap_or_else(|error| error.into_inner())[offset + index] =
                        Some(vector);
                }
            });
        }
    });

    let slots = results
        .into_inner()
        .unwrap_or_else(|error| error.into_inner());
    let mut vectors = Vec::with_capacity(slots.len());
    for slot in slots {
        let vector = slot
            .expect("embedding worker did not fill its result")
            .map_err(|error| KvError::embedding(format!("{error:#}")))?;
        let vector = hex::normalize(vector)?;
        if vector.len() as i64 != dim {
            return Err(KvError::invalid_vector(format!(
                "embedding dimension mismatch: expected {dim}, got {}",
                vector.len()
            )));
        }
        vectors.push(vector);
    }
    Ok(vectors)
}

/// Upsert a text group identified by `id`.
///
/// - creates the collection with the embedder's default dimension/model if it
///   does not exist;
/// - embeds all texts in parallel before touching the existing group;
/// - deletes every existing record whose key starts with `{id}:`;
/// - writes each text as `{id}:{index}` with `value` and `text` set to the text.
///
/// The delete and write are sequential, not transactional: if writing fails,
/// the previous group has already been removed.
pub fn upsert_texts(
    store: &Store,
    collection_code: &str,
    id: &str,
    texts: &[String],
) -> Result<UpsertResult> {
    let started = Instant::now();
    store.ensure_schema()?;
    validate_code(collection_code)?;
    validate_key(id)?;
    if id.contains(':') {
        return Err(KvError::invalid_key(id));
    }
    if texts.len() > MAX_BATCH {
        return Err(KvError::bad_request(format!(
            "at most {MAX_BATCH} texts per request"
        )));
    }

    let collection = match try_get_collection(store, collection_code)? {
        Some(collection) => collection,
        None => {
            let (collection, _) = put_collection(
                store,
                CollectionInput {
                    code: collection_code.to_string(),
                    dim: Some(store.embedder().dim() as i64),
                    model: Some(store.embedder().model().to_string()),
                    ..Default::default()
                },
            )?;
            collection
        }
    };

    if collection.state != 0 {
        return Err(KvError::readonly_collection(&collection.code));
    }
    let expected_dim = store.embedder().dim() as i64;
    if collection.dim != expected_dim {
        return Err(KvError::invalid_vector(format!(
            "collection dim {} does not match embedder dim {expected_dim}",
            collection.dim
        )));
    }
    if collection.model != store.embedder().model() {
        return Err(KvError::invalid_collection(format!(
            "collection model {} does not match embedder model {}",
            collection.model,
            store.embedder().model()
        )));
    }

    let mut items = Vec::with_capacity(texts.len());
    for (index, text) in texts.iter().enumerate() {
        if text.len() > MAX_TEXT_BYTES {
            return Err(KvError::value_too_large(format!(
                "text exceeds {MAX_TEXT_BYTES} bytes"
            )));
        }
        let key = format!("{id}:{index}");
        validate_key(&key)?;
        items.push(PutItem {
            key,
            value: Some(text.clone()),
            value_type: Some("text".to_string()),
            text: Some(text.clone()),
            ..Default::default()
        });
    }

    if !items.is_empty() {
        let vectors = embed_texts_parallel(store, texts, collection.dim)?;
        for (item, vector) in items.iter_mut().zip(vectors) {
            item.vector = Some(vector);
        }
    }

    let deleted = delete_prefix(store, &collection.code, &format!("{id}:"))?;

    if items.is_empty() {
        return Ok(UpsertResult {
            collection: collection.code,
            id: id.to_string(),
            deleted,
            written: 0,
            skipped: 0,
            failed: 0,
            errors: Vec::new(),
            model: store.embedder().model().to_string(),
            dim: collection.dim,
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
    }

    let result = put_records(store, &collection.code, &items)?;
    Ok(UpsertResult {
        collection: collection.code,
        id: id.to_string(),
        deleted,
        written: result.written,
        skipped: result.skipped,
        failed: result.failed,
        errors: result.errors,
        model: result.model,
        dim: result.dim,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

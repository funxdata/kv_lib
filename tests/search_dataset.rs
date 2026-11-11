mod common;

use common::TestDb;
use kv_lib::Store;
use kv_lib::embedding::Embedder;
use kv_lib::search::search;
use kv_lib::store::{CollectionInput, PutItem, delete_collection, put_collection, put_records};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const COLLECTION: &str = "search-benchmark";
const DIM: i64 = 1024;
const CHUNK: usize = 500;

/// Deterministic, high-discrimination embedder for repeatable dataset runs.
struct HashEmbedder {
    dim: usize,
}

impl Embedder for HashEmbedder {
    fn model(&self) -> &str {
        "hash-embed"
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn embed(&self, text: &str) -> anyhow::Result<Vec<f32>> {
        let mut vector = Vec::with_capacity(self.dim);
        let mut counter = 0u32;
        while vector.len() < self.dim {
            let mut hasher = Sha256::new();
            hasher.update(text.as_bytes());
            hasher.update(counter.to_le_bytes());
            let digest = hasher.finalize();
            for chunk in digest.chunks(4) {
                if vector.len() == self.dim {
                    break;
                }
                let raw = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                vector.push(raw as f32 / u32::MAX as f32 - 0.5);
            }
            counter += 1;
        }
        let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
        if norm > 0.0 {
            for value in &mut vector {
                *value /= norm;
            }
        }
        Ok(vector)
    }
}

#[derive(Debug, Deserialize)]
struct Doc {
    id: String,
    title: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct Query {
    id: String,
    query: String,
    target_id: String,
    min_score: f32,
}

#[derive(Debug, Deserialize)]
struct UnrelatedQuery {
    id: String,
    query: String,
    min_score: f32,
}

fn millis(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 1000.0 * 100.0).round() / 100.0
}

fn load_json<T: for<'de> Deserialize<'de>>(name: &str) -> Vec<T> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("datasets")
        .join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|err| panic!("failed to parse {}: {err}", path.display()))
}

/// Deterministic dataset benchmark: 1000 documents, 100 relevant queries and
/// 10 unrelated queries. Run with:
/// `cargo test --test search_dataset -- --nocapture`
#[test]
fn search_dataset_benchmark() {
    let total_started = Instant::now();
    let docs: Vec<Doc> = load_json("search_corpus_1000.json");
    let queries: Vec<Query> = load_json("search_queries_100.json");
    let unrelated: Vec<UnrelatedQuery> = load_json("search_unrelated_10.json");
    assert_eq!(docs.len(), 1000);
    assert_eq!(queries.len(), 100);
    assert_eq!(unrelated.len(), 10);

    let store = Store::new(
        Arc::new(TestDb::new()),
        Arc::new(HashEmbedder { dim: DIM as usize }),
    );
    let load_started = Instant::now();
    put_collection(
        &store,
        CollectionInput {
            code: COLLECTION.into(),
            dim: Some(DIM),
            model: Some("hash-embed".into()),
            index_min_rows: Some(0),
            shard_max_mb: Some(0),
            ..Default::default()
        },
    )
    .expect("create benchmark collection");
    let load_ms = millis(load_started.elapsed());

    let put_started = Instant::now();
    let mut written = 0usize;
    for chunk in docs.chunks(CHUNK) {
        let items: Vec<PutItem> = chunk
            .iter()
            .map(|doc| PutItem {
                key: doc.id.clone(),
                value: Some(doc.content.clone()),
                text: Some(format!("{}\n{}", doc.title, doc.content)),
                ..Default::default()
            })
            .collect();
        let result = put_records(&store, COLLECTION, &items).expect("insert benchmark docs");
        written += result.written;
        assert_eq!(result.failed, 0, "{:?}", result.errors);
    }
    let put_ms = millis(put_started.elapsed());
    assert_eq!(written, docs.len());

    let mut query_reports = Vec::with_capacity(queries.len());
    let mut query_embedding_ms = 0.0f64;
    let mut query_search_ms = 0.0f64;
    for query in &queries {
        let embed_started = Instant::now();
        let vector = store.embedder().embed(&query.query).expect("embed query");
        let embed_ms = millis(embed_started.elapsed());

        let search_started = Instant::now();
        let hits =
            search(&store, COLLECTION, vector, 10, query.min_score, None).expect("search query");
        let search_ms = millis(search_started.elapsed());
        query_embedding_ms += embed_ms;
        query_search_ms += search_ms;

        let hit = hits
            .iter()
            .find(|hit| hit.key == query.target_id)
            .unwrap_or_else(|| {
                panic!(
                    "query {} did not find target {} with threshold {}: {:?}",
                    query.id,
                    query.target_id,
                    query.min_score,
                    hits.iter()
                        .map(|hit| (&hit.key, hit.score))
                        .collect::<Vec<_>>()
                )
            });
        let rank = hits
            .iter()
            .position(|hit| hit.key == query.target_id)
            .map(|index| index + 1)
            .unwrap_or(0);

        query_reports.push(json!({
            "id": query.id,
            "query": query.query,
            "target_id": query.target_id,
            "min_score": query.min_score,
            "rank": rank,
            "score": hit.score,
            "embedding_ms": embed_ms,
            "search_ms": search_ms,
        }));
    }

    let mut unrelated_reports = Vec::with_capacity(unrelated.len());
    let mut unrelated_search_ms = 0.0f64;
    for query in &unrelated {
        let vector = store
            .embedder()
            .embed(&query.query)
            .expect("embed unrelated query");
        let measurement = search(&store, COLLECTION, vector.clone(), 5, 0.0, None)
            .expect("measure unrelated query");
        let started = Instant::now();
        let hits = search(&store, COLLECTION, vector, 5, query.min_score, None)
            .expect("search unrelated query");
        let elapsed = millis(started.elapsed());
        unrelated_search_ms += elapsed;
        if query.min_score > 0.0 {
            assert!(
                hits.is_empty(),
                "unrelated query {} unexpectedly matched at threshold {}: {:?}",
                query.id,
                query.min_score,
                hits.iter()
                    .map(|hit| (&hit.key, hit.score))
                    .collect::<Vec<_>>()
            );
        }
        unrelated_reports.push(json!({
            "id": query.id,
            "query": query.query,
            "min_score": query.min_score,
            "hit_count": hits.len(),
            "top_score": measurement.first().map(|hit| hit.score),
            "search_ms": elapsed,
        }));
    }

    let total_ms = millis(total_started.elapsed());
    let report = json!({
        "generated_at_unix": SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0),
        "model": "hash-embed",
        "dim": DIM,
        "corpus": docs.len(),
        "queries": queries.len(),
        "unrelated": unrelated.len(),
        "timings": {
            "load_ms": load_ms,
            "put_ms": put_ms,
            "query_embedding_ms": (query_embedding_ms * 100.0).round() / 100.0,
            "query_search_ms": (query_search_ms * 100.0).round() / 100.0,
            "unrelated_search_ms": (unrelated_search_ms * 100.0).round() / 100.0,
            "total_ms": total_ms,
        },
        "results": query_reports,
        "unrelated_results": unrelated_reports,
    });

    let output = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("search_dataset_report.json");
    std::fs::write(
        &output,
        serde_json::to_string_pretty(&report).expect("serialize dataset report"),
    )
    .expect("write dataset report");

    delete_collection(&store, COLLECTION, true).expect("cleanup benchmark collection");

    println!(
        "search dataset: {} docs, {} queries, {} unrelated, total {:.2} ms",
        docs.len(),
        queries.len(),
        unrelated.len(),
        total_ms
    );
    println!("report: {}", output.display());
}

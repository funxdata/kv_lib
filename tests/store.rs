mod common;

use common::{TestDb, TestEmbedder};
use kv_lib::Store;
use kv_lib::search::search;
use kv_lib::store::{
    CollectionInput, PutItem, delete_collection, delete_records, get_records, list_collections,
    list_shards, put_collection, put_records, rebuild, stats, upsert_texts,
};
use kv_lib::utils::db::SqliteDb;
use kv_lib::utils::hex;
use std::sync::Arc;

fn store() -> Store {
    Store::new(Arc::new(TestDb::new()), Arc::new(TestEmbedder::new(4)))
}

fn create_collection(store: &Store, code: &str, index_min_rows: i64) {
    put_collection(
        store,
        CollectionInput {
            code: code.to_string(),
            dim: Some(4),
            model: Some("test-embed".to_string()),
            index_min_rows: Some(index_min_rows),
            ..Default::default()
        },
    )
    .expect("create collection");
}

fn item(key: &str, value: &str, text: &str) -> PutItem {
    PutItem {
        key: key.to_string(),
        value: Some(value.to_string()),
        text: Some(text.to_string()),
        ..Default::default()
    }
}

#[test]
fn seeds_collections() {
    let store = store();
    let collections = list_collections(&store).expect("list collections");
    let codes: Vec<&str> = collections
        .iter()
        .map(|info| info.collection.code.as_str())
        .collect();
    assert_eq!(codes, vec!["prompt", "plugin", "skill", "material"]);
}

#[test]
fn put_get_delete_records() {
    let store = store();
    create_collection(&store, "demo", 0);

    let result = put_records(
        &store,
        "demo",
        &[item("a", "alpha", "alpha"), item("b", "beta", "beta")],
    )
    .expect("put");
    assert_eq!(result.written, 2);
    assert_eq!(result.skipped, 0);
    assert_eq!(result.failed, 0);

    let fetched = get_records(&store, "demo", &["a".into(), "missing".into()], false).expect("get");
    assert_eq!(fetched.list.len(), 1);
    assert_eq!(fetched.list[0]["has_vector"], true);
    assert_eq!(fetched.missing, vec!["missing"]);

    let deleted = delete_records(&store, "demo", &["a".to_string()], false).expect("delete");
    assert_eq!(deleted.deleted, 1);
    assert!(deleted.missing.is_empty());

    let after = get_records(&store, "demo", &["a".to_string()], false).expect("get after delete");
    assert_eq!(after.list.len(), 0);
    assert_eq!(after.missing, vec!["a"]);
}

#[test]
fn embeds_and_searches_with_cache() {
    let store = store();
    create_collection(&store, "demo", 1);
    put_records(
        &store,
        "demo",
        &[
            item("alpha", "alpha", "alpha"),
            item("beta", "beta", "beta"),
        ],
    )
    .expect("put");

    let query = store.embedder().embed("alpha").expect("embed query");
    let hits = search(&store, "demo", query, 2, 0.0, None).expect("search");
    assert_eq!(hits.first().map(|hit| hit.key.as_str()), Some("alpha"));

    let query = store.embedder().embed("alpha").expect("embed query");
    let hits = search(&store, "demo", query, 5, 0.0, Some(&["beta".to_string()]))
        .expect("search candidate");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].key, "beta");

    let query = store.embedder().embed("alpha").expect("embed query");
    let hits = search(&store, "demo", query, 5, 0.99, None).expect("search min_score");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].key, "alpha");
}

#[test]
fn embed_rebuilds_missing_vectors() {
    let store = store();
    create_collection(&store, "demo", 0);
    put_records(&store, "demo", &[item("alpha", "alpha", "alpha")]).expect("put");
    delete_records(&store, "demo", &["alpha".to_string()], true).expect("clear vector");

    let embedded = kv_lib::store::embed_records(&store, "demo", None, None, None, false)
        .expect("embed records");
    assert_eq!(embedded.processed, 1);
    assert_eq!(embedded.failed, 0);

    let query = store.embedder().embed("alpha").expect("embed query");
    let hits = search(&store, "demo", query, 1, 0.0, None).expect("search");
    assert_eq!(hits[0].key, "alpha");
}

#[test]
fn version_conflict_is_reported() {
    let store = store();
    create_collection(&store, "demo", 0);
    put_records(&store, "demo", &[item("a", "alpha", "alpha")]).expect("put");

    let mut update = item("a", "beta", "beta");
    update.if_version = Some(99);
    let result = put_records(&store, "demo", &[update]).expect("batch result");
    assert_eq!(result.failed, 1);
    assert_eq!(result.errors[0].code, 409101);
}

#[test]
fn non_empty_collection_requires_hard_delete() {
    let store = store();
    create_collection(&store, "demo", 0);
    put_records(&store, "demo", &[item("a", "alpha", "alpha")]).expect("put");

    let err = delete_collection(&store, "demo", false).expect_err("must refuse");
    assert_eq!(err.code, 400608);
    let (shards, records) = delete_collection(&store, "demo", true).expect("hard delete");
    assert_eq!(shards, 1);
    assert_eq!(records, 1);
}

#[test]
fn stats_and_rebuild_cover_all_actions() {
    let store = store();
    create_collection(&store, "demo", 0);
    put_records(&store, "demo", &[item("a", "alpha", "alpha")]).expect("put");

    let value = stats(&store, Some("demo")).expect("stats");
    assert_eq!(value["collections"][0]["rows"], 1);
    assert_eq!(value["collections"][0]["vectors"], 1);

    assert!(
        rebuild(&store, "demo", "index", true).expect("rebuild index")["rebuilt"]
            .as_bool()
            .unwrap()
    );
    assert_eq!(
        rebuild(&store, "demo", "shards", false).expect("rebuild shards")["processed"],
        1
    );
    assert_eq!(
        rebuild(&store, "demo", "text_hash", false).expect("rebuild hash")["processed"],
        1
    );
    let err = rebuild(&store, "demo", "unknown", false).expect_err("bad action");
    assert_eq!(err.code, 400102);
}

#[test]
fn validates_keys_values_and_vectors() {
    let store = store();
    create_collection(&store, "demo", 0);

    let result = put_records(
        &store,
        "demo",
        &[PutItem {
            key: "bad key".into(),
            ..Default::default()
        }],
    )
    .expect("batch result");
    assert_eq!(result.failed, 1);
    assert_eq!(result.errors[0].code, 400601);

    let result = put_records(
        &store,
        "demo",
        &[PutItem {
            key: "json".into(),
            value: Some("{not json}".into()),
            value_type: Some("json".into()),
            ..Default::default()
        }],
    )
    .expect("batch result");
    assert_eq!(result.failed, 1);

    let result = put_records(
        &store,
        "demo",
        &[PutItem {
            key: "vector".into(),
            vector: Some(vec![1.0, 0.0]),
            ..Default::default()
        }],
    )
    .expect("batch result");
    assert_eq!(result.failed, 1);
    assert_eq!(result.errors[0].code, 400602);
}

#[test]
fn readonly_collection_rejects_writes() {
    let store = store();
    create_collection(&store, "demo", 0);
    put_records(&store, "demo", &[item("a", "alpha", "alpha")]).expect("put");
    put_collection(
        &store,
        CollectionInput {
            code: "demo".into(),
            state: Some(1),
            ..Default::default()
        },
    )
    .expect("set readonly");

    let err = put_records(&store, "demo", &[item("a", "alpha", "alpha")]).expect_err("readonly");
    assert_eq!(err.code, 400605);
    let err =
        delete_records(&store, "demo", &["a".to_string()], false).expect_err("readonly delete");
    assert_eq!(err.code, 400605);
}

#[test]
fn rank_persists_and_orders_get_and_search() {
    let store = store();
    create_collection(&store, "ranked", 0);
    put_records(
        &store,
        "ranked",
        &[
            PutItem {
                key: "a".into(),
                value: Some("a".into()),
                text: Some("导出 PDF 文档".into()),
                rank: Some(2),
                ..Default::default()
            },
            PutItem {
                key: "b".into(),
                value: Some("b".into()),
                text: Some("导出 PDF 文档图片".into()),
                rank: Some(1),
                ..Default::default()
            },
            item("c", "c", "导出 PDF"),
        ],
    )
    .expect("put ranked");

    let got = get_records(
        &store,
        "ranked",
        &["a".to_string(), "b".to_string(), "c".to_string()],
        false,
    )
    .expect("get ranked");
    let ranks: Vec<i64> = got
        .list
        .iter()
        .map(|record| record["rank"].as_i64().expect("rank"))
        .collect();
    assert_eq!(ranks, vec![2, 1, 0]);

    let query = store.embedder().embed("导出 PDF").expect("embed query");
    let hits = search(&store, "ranked", query, 3, -1.0, None).expect("search ranked");
    let hit_keys: Vec<&str> = hits.iter().map(|hit| hit.key.as_str()).collect();
    // 搜索结果优先按 score 降序，rank 只用于同分排序。
    assert_eq!(hit_keys, vec!["c", "b", "a"]);
    assert!(hits.windows(2).all(|pair| pair[0].score >= pair[1].score));
}

#[test]
fn sqlite_db_adapter_initializes_schema() {
    let dir = std::env::temp_dir().join(format!(
        "kv_lib_sqlite_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_nanos()
    ));
    let store = Store::new(
        Arc::new(SqliteDb::new(&dir)),
        Arc::new(TestEmbedder::new(4)),
    );
    let collections = list_collections(&store).expect("seed sqlite schema");
    assert_eq!(collections.len(), 4);
    drop(store);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn rejects_non_ascii_vector_hex() {
    assert!(hex::decode("中aaaaa").is_err());
}

#[test]
fn force_rewrites_and_text_hash_must_match() {
    let store = store();
    create_collection(&store, "demo", 0);
    put_records(&store, "demo", &[item("a", "alpha", "alpha")]).expect("put");

    let mut forced = item("a", "alpha", "alpha");
    forced.force = true;
    let result = put_records(&store, "demo", &[forced]).expect("force put");
    assert_eq!(result.written, 1);
    assert_eq!(result.skipped, 0);

    let mut mismatched = item("a", "alpha", "alpha");
    mismatched.text_hash = Some("not-the-hash".to_string());
    let result = put_records(&store, "demo", &[mismatched]).expect("batch result");
    assert_eq!(result.failed, 1);
    assert_eq!(result.errors[0].code, 400102);
}

#[test]
fn rejects_collection_model_mismatch_for_text_embedding() {
    let store = store();
    create_collection(&store, "demo", 0);
    put_collection(
        &store,
        CollectionInput {
            code: "demo".into(),
            model: Some("other-model".into()),
            ..Default::default()
        },
    )
    .expect("update model");
    let result = put_records(&store, "demo", &[item("a", "alpha", "alpha")]).expect("batch result");
    assert_eq!(result.failed, 1);
    assert_eq!(result.errors[0].code, 400604);
}

#[test]
fn empty_put_does_not_create_a_shard() {
    let store = store();
    create_collection(&store, "demo", 0);
    let result = put_records(&store, "demo", &[]).expect("empty put");
    assert_eq!(result.written, 0);
    assert!(
        list_shards(&store, "demo", true)
            .expect("list shards")
            .is_empty()
    );
}

#[test]
fn upsert_texts_creates_collection_and_replaces_group() {
    let store = store();
    let first = upsert_texts(
        &store,
        "upserted",
        "uuid-1",
        &["alpha".to_string(), "beta".to_string()],
    )
    .expect("first upsert");
    assert_eq!(first.deleted, 0);
    assert_eq!(first.written, 2);
    assert_eq!(first.failed, 0);

    let collections = list_collections(&store).expect("list collections");
    let created = collections
        .iter()
        .find(|info| info.collection.code == "upserted")
        .expect("collection auto-created");
    assert_eq!(created.collection.dim, 4);

    let fetched = get_records(
        &store,
        "upserted",
        &["uuid-1:0".to_string(), "uuid-1:1".to_string()],
        false,
    )
    .expect("get group");
    assert_eq!(fetched.list.len(), 2);

    let second =
        upsert_texts(&store, "upserted", "uuid-1", &["gamma".to_string()]).expect("replace group");
    assert_eq!(second.deleted, 2);
    assert_eq!(second.written, 1);

    let old =
        get_records(&store, "upserted", &["uuid-1:1".to_string()], false).expect("get old key");
    assert_eq!(old.missing, vec!["uuid-1:1"]);

    let current =
        get_records(&store, "upserted", &["uuid-1:0".to_string()], false).expect("get new key");
    assert_eq!(current.list[0]["value"], "gamma");

    let query = store.embedder().embed("gamma").expect("embed query");
    let hits = search(&store, "upserted", query, 1, 0.0, None).expect("search after upsert");
    assert_eq!(hits[0].key, "uuid-1:0");

    let invalid = upsert_texts(&store, "upserted", "bad:id", &["x".to_string()])
        .expect_err("id with colon must be rejected");
    assert_eq!(invalid.code, 400601);

    let cleared = upsert_texts(&store, "upserted", "uuid-1", &[]).expect("clear group");
    assert_eq!(cleared.deleted, 1);
    assert_eq!(cleared.written, 0);
    let gone =
        get_records(&store, "upserted", &["uuid-1:0".to_string()], false).expect("get cleared key");
    assert_eq!(gone.missing, vec!["uuid-1:0"]);
}

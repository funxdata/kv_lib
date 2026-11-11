mod common;

use common::TestDb;
use kv_lib::Store;
use kv_lib::embedding::default_embedder;
use kv_lib::store::{delete_collection, stats, upsert_texts};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

const COLLECTION: &str = "qwen-embed-20";
const GROUP: &str = "batch-20";

/// Measures qwen model load + parallel embedding + database write for 20 texts.
///
/// Run with:
/// `cargo test --test qwen_embed_20 -- --ignored --nocapture`
#[test]
#[ignore = "requires qwen3-embed GGUF model"]
fn qwen_embed_twenty_records_timing() {
    let store = Store::new(Arc::new(TestDb::new()), default_embedder());
    let texts: Vec<String> = vec![
        "导出 PDF 文档，保持页面尺寸和出血设置。".to_string(),
        "蓝色科技背景素材，深蓝渐变与光效。".to_string(),
        "批量重命名图层并整理页面结构。".to_string(),
        "检查印刷文件的裁切线和套准标记。".to_string(),
        "为海报建立网格、对齐和视觉层级。".to_string(),
        "使用蒙版和通道处理复杂抠图。".to_string(),
        "调整图片分辨率并保持清晰度。".to_string(),
        "设计一套适合品牌活动的主色板。".to_string(),
        "检查色彩对比度并优化可读性。".to_string(),
        "建立可复用的组件和样式库。".to_string(),
        "批量导出不同尺寸的社交媒体图片。".to_string(),
        "使用脚本自动化重复的排版操作。".to_string(),
        "整理素材标签并建立收藏夹。".to_string(),
        "为插件配置访问权限和审计日志。".to_string(),
        "检查敏感信息并设置访问策略。".to_string(),
        "将长文档拆分为可管理的章节。".to_string(),
        "为印刷文件添加套准和裁切标记。".to_string(),
        "使用滤镜统一多张图片的视觉风格。".to_string(),
        "按页面内容建立清晰的视觉层级。".to_string(),
        "记录版本并比较不同设计稿的差异。".to_string(),
    ];

    let started = Instant::now();
    let result = upsert_texts(&store, COLLECTION, GROUP, &texts)
        .expect("qwen embed and write twenty records");
    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(result.written, 20);
    assert_eq!(result.failed, 0);
    assert!(result.errors.is_empty(), "{:?}", result.errors);

    let stats_value = stats(&store, Some(COLLECTION)).expect("stats after embed");
    let report = json!({
        "model": "qwen3-embed",
        "dim": 1024,
        "records": texts.len(),
        "threads": kv_lib::embedding::worker_count(),
        "threads_env": std::env::var("KV_EMBED_THREADS").ok(),
        "timings": {
            "total_from_model_start_ms": (total_ms * 100.0).round() / 100.0,
            "upsert_elapsed_ms": result.elapsed_ms,
        },
        "result": result,
        "stats": stats_value,
    });

    let output = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("qwen_embed_20_timing.json");
    std::fs::write(
        &output,
        serde_json::to_string_pretty(&report).expect("serialize qwen embed report"),
    )
    .expect("write qwen embed report");

    delete_collection(&store, COLLECTION, true).expect("cleanup");
    println!(
        "qwen embed 20 records: {:.2} ms (upsert {} ms), report: {}",
        total_ms,
        result.elapsed_ms,
        output.display()
    );
}

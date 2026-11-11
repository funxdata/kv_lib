# 搜索数据集

本目录包含搜索回归和性能测试使用的数据。`multiturn_chat.json` 是本地大文件，仍由 `.gitignore` 排除。

## 文件

| 文件 | 数量 | 说明 |
| --- | --- | --- |
| `search_corpus_1000.json` | 1000 | 搜索语料，每条包含 `id`、`title`、`content`、`category`、`keywords` |
| `search_queries_100.json` | 100 | 对应查询，包含目标文档 `target_id` 和命中阈值 `min_score` |
| `search_unrelated_10.json` | 10 | 与语料无关的查询，使用 `min_score` 验证不应命中 |

## 阈值说明

100 条相关查询当前标注 `min_score = 0.99`。对应目标在测试中使用确定性 `hash-embed`（1024 维）生成的向量相似度约为 `0.998`，因此 `0.99` 可以稳定命中目标。

10 条无关查询标注 `min_score = 0.5`，当前 `hash-embed` 下的最高分约为 `0.13`，因此不会返回结果。

这些阈值与嵌入模型相关，只适用于 `search_dataset` 的确定性测试嵌入器。真实 qwen3-embed 的阈值会不同，应由 `tests/qwen_smoke.rs` 单独验证。

## 测试与报告

```bash
cargo test --test search_dataset -- --nocapture
```

测试执行时间和明细写入 `target/search_dataset_report.json`，Markdown 分析报告为 `docs/search_dataset_report.md`。

现有 smoke 报告：

- `target/kv_smoke_timing.json` → `docs/kv_smoke_timing.md`
- `target/qwen_smoke_timing.json` → `docs/qwen_smoke_timing.md`

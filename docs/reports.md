# 测试报告索引

本目录保留 Markdown 分析报告；原始 JSON 由测试生成到 `target/`，不放入 `docs/`。

## 报告

| 报告 | 原始数据 | 说明 |
| --- | --- | --- |
| [KV smoke 分析](kv_smoke_timing.md) | `target/kv_smoke_timing.json` | 128 维、1000 条记录的端到端流程 |
| [Qwen smoke 分析](qwen_smoke_timing.md) | `target/qwen_smoke_timing.json` | 真实 qwen3-embed + turbovec 冒烟 |
| [Qwen 5 条写入分析](qwen_embed_5_timing.md) | `target/qwen_embed_5_timing.json` | 模型加载、并行嵌入、数据库写入 |
| [Qwen 20 条写入分析](qwen_embed_20_timing.md) | `target/qwen_embed_20_timing.json` | 20 条写入并与 5 条对比 |
| [搜索数据集分析](search_dataset_report.md) | `target/search_dataset_report.json` | 1000 条语料、100 条相关查询、10 条无关查询 |

## 核心结论

- 冷搜索主要耗时在索引构建，预热后搜索为毫秒级。
- 真实 qwen 的首次请求包含模型加载，固定成本较高。
- Qwen 5 条写入 1647.18 ms，20 条写入 3361.37 ms。
- 搜索数据集相关查询全部命中第 1 名，无关查询在阈值下全部过滤。

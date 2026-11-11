# KV smoke 执行分析

## 概览

| 项目 | 值 |
| --- | --- |
| 维度 | 128 |
| 记录数 | 1000 |
| 总耗时 | 1044.11 ms |
| 首条搜索结果 | `doc-0090` |
| 首条搜索分数 | 0.654643 |

## 阶段耗时

| 阶段 | 耗时 |
| --- | ---: |
| `schema_seed` | 1.25 ms |
| `create_collection` | 0.12 ms |
| `put_1000` | 187.11 ms |
| `get_10` | 0.31 ms |
| `search_cold` | 706.04 ms |
| `search_warm` | 1.56 ms |
| `delete_vector_500` | 5.00 ms |
| `embed_repair_500` | 93.01 ms |
| `stats_before` | 0.51 ms |
| `rebuild_index` | 44.52 ms |
| `delete_250` | 3.47 ms |
| `stats_after` | 0.47 ms |
| `delete_collection` | 0.23 ms |

## 分析

- 写入 1000 条约 187.11 ms。
- 冷搜索包含索引构建，约 706.04 ms。
- 热搜索约 1.56 ms，索引缓存生效后延迟明显下降。
- 该测试使用确定性测试嵌入器，不代表真实 qwen 模型的嵌入耗时。

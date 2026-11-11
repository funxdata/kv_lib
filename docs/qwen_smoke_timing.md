# Qwen smoke 执行分析

## 概览

| 项目 | 值 |
| --- | --- |
| 模型 | qwen3-embed |
| 维度 | 1024 |
| 记录数 | 3 |
| 总耗时 | 2279.52 ms |
| 首条搜索 key | `pdf` |
| 首条搜索分数 | 0.827430 |

## 阶段耗时

| 阶段 | 耗时 |
| --- | ---: |
| `schema_seed` | 1.71 ms |
| `create_collection` | 0.17 ms |
| `qwen_embed_put_3` | 1423.71 ms |
| `qwen_embed_query` | 136.60 ms |
| `turbovec_search_cold` | 714.34 ms |
| `turbovec_search_warm` | 2.46 ms |
| `stats` | 0.40 ms |

## 分析

- 首次写入 3 条包含模型初始化和向量化，约 1423.71 ms。
- 冷搜索包含 turbovec 索引构建，约 714.34 ms。
- 预热后搜索约 2.46 ms。
- 记录数只有 3 条，不能直接用该结果推算大规模吞吐。

# kv_lib 对外接口

> 基于当前代码（版本 `0.1.5`）整理，整理日期 2026-11-16。
> 数据结构见 [`db.md`](db.md)，整体实现见 [`design.md`](design.md)。

## 1. 调用约定

### 1.1 导出符号

Rust 实际导出的 C ABI 符号：

| 符号 | 用途 |
| --- | --- |
| `kv_collection` | 集合列表、统计、创建 / 更新 |
| `kv_embed` | 文本组写入与向量化、重建索引/统计/哈希 |
| `kv_record` | 记录 CRUD：`put` / `list` / `delete` / `get` |
| `kv_search` | 按 `query` 文本检索 |

符号均以 `kv_` 开头；该库是底层搜索库，由其它库通过 C ABI 直接调用，不提供 HTTP 路由。

记录 CRUD 通过 `kv_record` 提供给宿主；`kv_embed` 仍用于按 `id` 的文本组 upsert 与重建。

### 1.2 C 签名

```c
int kv_xxx(const char *json_in, char *json_out);
```

- `json_in`：NUL 结尾的 UTF-8 JSON 请求；空字符串按 `{}` 处理；
- `json_out`：调用方提供的输出缓冲区；`kv_search` 至少 1 MiB，其余接口至少 64 KiB；
- 返回值：
  - `0`：已写入响应；
  - `-1`：`json_out` 为空指针；
  - `-2`：响应内容达到或超过对应上限，未写入。

业务错误不会通过负数返回值表达，而是放在响应的 `code` 字段中。

### 1.3 响应包

成功：

```json
{"code": 200, "data": {...}, "msg": "success"}
```

失败：

```json
{"code": 400601, "data": {}, "msg": "invalid key: ..."}
```

### 1.4 `action` 默认值

| 符号 | `action` 默认值 | 可用 action |
| --- | --- | --- |
| `kv_collection` | `list` | `list` / `put` / `stats` |
| `kv_embed` | `embed` | `embed` / `rebuild` |
| `kv_record` | `list` | `put` / `list` / `delete` / `get` |
| `kv_search` | 无 `action` | 总是执行检索 |

未知 action 返回 `400102`。

## 2. 错误码

| code | 含义 |
| --- | --- |
| `400100` | `json_in` 为空指针 |
| `400101` | 请求不是 UTF-8 |
| `400102` | JSON/反序列化错误、未知 action、缺少必填字段、分页/数量等参数非法 |
| `400600` | 未知集合（`unknown collection`） |
| `400601` | 非法 key |
| `400602` | 向量维度不匹配（集合 dim 与嵌入器不一致） |
| `400603` | 非法检索：缺少 query、提供了不支持的 vector、候选超过限制 |
| `400604` | 非法集合编码（自动创建或内部集合操作） |
| `400605` | 集合只读/禁用 |
| `400606` | 文本超过 64 KiB |
| `500600` | 嵌入失败 |
| `500601` | 数据库调用失败 |
| `500602` | 分片创建失败 |
| `500603` | 索引构建/缓存失败 |

## 3. 集合接口 `kv_collection`

集合的创建 / 更新通过 `put` 提供；删除仍由内部代码维护。本接口同时提供列表和统计。

### 3.1 `list`

请求：

```json
{"action":"list","page":1,"page_size":20}
```

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `page` | 1 | 页码，最小 1 |
| `page_size` | 20 | 每页数量，限制 1..=100 |

响应：

```json
{
  "list": [
    {
      "code": "plugin",
      "name": "插件能力",
      "description": "插件能力描述向量",
      "dim": 1024,
      "model": "qwen3-embed",
      "shard_max_mb": 16,
      "index_min_rows": 0,
      "state": 0,
      "generation": 0,
      "sort": 20,
      "created_at": "...",
      "updated_at": "...",
      "row_count": 0,
      "shard_count": 0,
      "size_bytes": 0
    }
  ],
  "page": 1,
  "page_size": 20,
  "total": 4
}
```

`row_count` / `size_bytes` 来自 `kv_shard` 缓存，可能不是实时值。

### 3.2 `stats`

请求：

```json
{"action":"stats"}
{"action":"stats","collection":"plugin"}
```

响应：

```json
{
  "collections": [
    {
      "code": "plugin",
      "rows": 42,
      "shards": 1,
      "vectors": 40,
      "size_bytes": 123456,
      "generation": 3,
      "index": "fresh"
    }
  ],
  "totals": {
    "collections": 4,
    "shards": 4,
    "rows": 100,
    "vectors": 90,
    "size_bytes": 456789
  },
  "index": {"cached": 1, "stale": 0}
}
```

单集合 `index` 状态：

- `fresh`：索引缓存命中；
- `stale`：有数据但当前 generation 未缓存；
- `none`：没有可用索引数据。

### 3.3 `put`

请求：

```json
{
  "action": "put",
  "code": "chat_think",
  "name": "聊天思考",
  "description": "think 阶段检索词与技能",
  "dim": 1024,
  "model": "qwen3-embed",
  "shard_max_mb": 16,
  "index_min_rows": 0,
  "state": 0,
  "sort": 10
}
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `code` | 是 | 集合编码 |
| `name` / `description` | 否 | 缺省保留原值；新建时 `name` 默认为 `code` |
| `dim` / `model` | 否 | 新建时默认 `1024` / `qwen3-embed`；已有集合改变 `dim` 且含记录时拒绝 |
| `shard_max_mb` / `index_min_rows` / `state` / `sort` | 否 | 缺省保留原值或默认值 |

响应：

```json
{ "collection": { "code": "chat_think", "name": "聊天思考", "dim": 1024 }, "created": true }
```

已存在时只更新传入字段，`created` 为 `false`。

## 4. 向量化接口 `kv_embed`

### 4.1 `embed`

请求：

```json
{"action":"embed","collection":"plugin","id":"550e8400-e29b-41d4-a716-446655440000","texts":["文字内容1","文字内容2"]}
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `collection` | 是 | 集合编码；不存在时自动创建 |
| `id` | 是 | 文本组的唯一编号，推荐 UUID；不能包含 `:`；作为记录 key 前缀 |
| `texts` | 是 | 文本数组，最多 500 条；单条 ≤64 KiB；空数组表示清空该组 |

内部流程：

1. 校验 `collection` 和 `id`；
2. 集合不存在时按嵌入器的维度/模型自动创建（默认 `dim=1024`、`model=qwen3-embed`，其余使用集合默认值）；
3. 删除所有 key 以 `{id}:` 开头的旧记录；
4. 为每条文本写入 `{id}:{index}`，`value` 和 `text` 均为文本内容，并生成向量。

删除与写入是顺序执行、非事务的；如果写入阶段失败，旧组已经被删除。空 `texts` 只执行删除，用于清空该 id。

响应：

```json
{
  "collection": "plugin",
  "id": "550e8400-e29b-41d4-a716-446655440000",
  "deleted": 2,
  "written": 2,
  "skipped": 0,
  "failed": 0,
  "errors": [],
  "model": "qwen3-embed",
  "dim": 1024,
  "elapsed_ms": 1234
}
```

`errors` 中的条目格式为 `{"key":"...","code":400602,"message":"..."}`。嵌入失败时记录仍可能以无向量状态写入，调用方需要检查 `errors`。

### 4.2 `rebuild`

请求：

```json
{"action":"rebuild","collection":"plugin","target":"index","force":false}
```

| `target` | 行为 |
| --- | --- |
| `index`（默认） | 清空集合索引缓存；`force=true` 时立即重建 |
| `shards` | 刷新所有非 `state=2` 分片的 `row_count` / `size_bytes` |
| `text_hash` | 按当前 `text` 重算所有非空文本的 `text_hash` |

响应：

```json
{"collection":"plugin","action":"index","rebuilt":true,"processed":0,"elapsed_ms":12}
```

未知 `target` 返回 `400102`。

## 5. 检索接口 `kv_search`

请求：

```json
{"collection":"plugin","query":"导出 PDF","top_k":5,"min_score":0.0,"with_value":false}
```

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `collection` | — | 必填 |
| `query` | — | 查询文本，必填；会 trim |
| `top_k` | 5 | 结果数量，限制 1..=100 |
| `min_score` | 0.0 | 最低相似度（点积） |
| `candidate_keys` | — | 只在这些 key 中检索 |
| `with_value` | false | 为 true 时补充 `value` / `value_type` / `meta` |

`vector` 参数不再支持；请求中出现 `vector` 会返回 `400603`。

响应：

```json
{
  "collection": "plugin",
  "model": "qwen3-embed",
  "dim": 1024,
  "query": "导出 PDF",
  "top_k": 5,
  "list": [
    {"key": "k1", "score": 0.93, "rank": 0}
  ]
}
```

`with_value=true` 时每个命中项额外包含 `value`、`value_type`、`meta`。

排序：`score` 降序 → `rank`（正数升序、未排名置后）→ `key`。

## 6. 典型调用

集合与记录的创建/更新/删除均由内部流程维护；FFI 只提供列表、统计、向量化与检索。

### 6.1 检索

```json
{"collection":"plugin","query":"导出 PDF","top_k":5,"with_value":true}
```

### 6.2 文本组写入与统计

```json
{"action":"embed","collection":"plugin","id":"uuid-1","texts":["文字内容1","文字内容2"]}
```

```json
{"action":"stats","collection":"plugin"}
```

## 7. 请求限制

| 项 | 限制 |
| --- | --- |
| `texts`（`embed`） | ≤500 条；单条 ≤64 KiB |
| `page_size`（仅集合 `list`） | 1..=100 |
| `top_k` | 1..=100 |
| `candidate_keys` | 精确扫描路径 ≤500 |
| 响应大小 | `kv_search` <1 MiB；其他接口 <64 KiB，否则 C 返回 `-2` |

## 8. 已知限制

- 高维向量按维度动态计算的页面从 SQLite 读取，可能产生较大的查询结果；
- 集合 `model` 不匹配会在 `embed` 时拒绝；`dim` 不匹配同样拒绝。
- `embed` 的删除与写入非事务，写入失败时会丢失该 id 的旧组。

完整问题列表见 [`../issues/README.md`](../issues/README.md)。

## 9. 记录接口 `kv_record`

宿主通过该接口维护 `kv_record`（`key` / `value` / `text` / `meta` / `rank`），与
`kv_embed` 的 `{id}:{index}` 文本组共用分片；`UNIQUE(key)` 仍是分片内约束。

### 9.1 `put`

请求：

```json
{
  "action": "put",
  "collection": "chat_think",
  "items": [
    {
      "key": "uuid:prompt:greeting",
      "value": "问候|你好",
      "text": "问候|你好",
      "meta": { "plugin_uuid": "uuid", "plugin_name": "think_base_call", "kind": "prompt" },
      "rank": 1,
      "force": false
    }
  ]
}
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `key` | 是 | 记录键；1..=128 字节 |
| `value` / `value_type` | 否 | `value_type` 为 `text` 或 `json`，默认 `text` |
| `text` / `text_hash` | 否 | `text` 非空时计算哈希并按集合模型向量化 |
| `meta` | 否 | JSON 对象，序列化后 ≤8 KiB |
| `rank` | 否 | 业务排序，正数升序，`0` 视为未排名 |
| `force` | 否 | `true` 时即使文本未变也重新嵌入 |
| `if_version` | 否 | 乐观锁；与现有版本不一致时该条失败 |

响应：

```json
{ "written": 1, "skipped": 0, "failed": 0, "errors": [], "model": "qwen3-embed", "dim": 1024 }
```

嵌入失败时记录可能以无向量状态写入，`errors` 会列出对应 key。

### 9.2 `list`

请求：

```json
{
  "action": "list",
  "collection": "chat_think",
  "prefix": "uuid:prompt:",
  "page": 1,
  "page_size": 100,
  "with_value": true
}
```

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `collection` | — | 必填 |
| `prefix` | 空 | 按 `key` 前缀过滤；空表示全部 |
| `page` / `page_size` | 1 / 20 | `page_size` 限制 1..=100 |
| `with_value` | true | 是否返回 `value` / `meta` |

响应：

```json
{
  "list": [
    {
      "key": "uuid:prompt:greeting",
      "value": "问候|你好",
      "value_type": "text",
      "version": 1,
      "rank": 1,
      "dim": 1024,
      "has_vector": true,
      "text_hash": "...",
      "created_at": "...",
      "updated_at": "...",
      "meta": {}
    }
  ],
  "total": 1,
  "page": 1,
  "page_size": 100
}
```

### 9.3 `delete`

请求：

```json
{ "action": "delete", "collection": "chat_think", "keys": ["uuid:prompt:greeting"] }
```

响应：

```json
{ "deleted": 1, "requested": 1, "missing": [] }
```

### 9.4 `get`

请求：

```json
{ "action": "get", "collection": "chat_think", "keys": ["uuid:prompt:greeting"], "with_vector": false }
```

响应：

```json
{ "list": [{ "key": "uuid:prompt:greeting", "value": "问候|你好", "meta": {} }], "missing": [] }
```

### 9.5 限制

- 单批 ≤500 条；`page_size` 1..=100；
- `meta` ≤8 KiB；`value` ≤256 KiB；`text` ≤64 KiB；
- 输出缓冲区 64 KiB（`kv_search` 为 1 MiB）。

# kv_lib 设计与实现说明

> 基于当前仓库代码整理，对应版本 `0.1.5`（`Cargo.toml` / `dytes.json`），整理日期 2026-11-11。
> README 中的版本号与符号名可能滞后，本文以源码为准。
> 数据结构见 [`db.md`](db.md)，对外接口见 [`ffi.md`](ffi.md)。

## 1. 项目定位

`kv_lib` 是一个面向 Piksel / cyctron 宿主的通用键值存储库，同时提供向量检索能力：

- 编译为 Rust `cdylib`（同时保留 `rlib` 供测试使用）；
- 通过 C ABI 导出 3 个入口函数，由其它库直接调用；不提供 HTTP 路由；
- 数据写入 SQLite，使用 `rusqlite`（`bundled`）；
- 文本向量化使用 `llama-cpp-2` 加载 qwen3-embed GGUF；
- 向量索引使用 `turbovec`，按集合缓存，并以集合 `generation` 作为失效依据。

工作区中的 `dytes.json` 声明了运行时依赖与发布产物：

| 项 | 值 |
| --- | --- |
| 类型 | `sys` |
| 系统依赖 | `database` 1.0.3 |
| 模型依赖 | `qwen3-embed` 1.0.0 |
| Windows 产物 | `./target/release/kv_lib.dll` → `kv_lib.dll` |
| Linux 产物 | `./target/release/libkv_lib.so` → `kv_lib.so` |
| macOS 产物 | `./target/release/libkv_lib.dylib` → `kv_lib.dylib` |

## 2. 目录与模块

```text
src/
├── lib.rs               # crate 入口与公开 re-export
├── ffi/
│   ├── mod.rs           # 仅模块声明
│   ├── handler.rs       # 全局 Store、请求/响应公共处理
│   ├── collection.rs    # kv_collection
│   └── vector.rs        # kv_embed / kv_search
├── utils/
│   ├── mod.rs           # 仅模块声明
│   ├── cjson.rs         # FFI 响应缓冲（默认 64 KiB，搜索 1 MiB）
│   ├── db.rs            # Db trait、SqliteDb、SQL 辅助函数
│   ├── embedding.rs     # qwen3-embed 文本向量化（llama-cpp-2）
│   ├── error.rs         # KvError（业务错误码）与 Result 别名
│   ├── hex.rs           # f32 向量与十六进制互转、归一化
│   ├── search.rs        # turbovec 索引缓存、索引检索、精确扫描
│   └── text_hash.rs     # SHA-256
└── store/
    ├── mod.rs           # 仅模块声明与 re-export
    ├── store.rs         # Store、ensure_schema
    ├── schema.rs        # 元数据表、分片表、迁移
    ├── collection.rs    # 集合 CRUD、校验、generation
    ├── shard.rs         # 分片创建、刷新、封存
    ├── record.rs        # 记录读写、批量、版本、rank
    ├── embed.rs         # 文本组 upsert / 批量补向量
    └── stats.rs         # 统计与 rebuild
```

## 3. 运行时结构

```text
宿主 (cyctron)
   │  C ABI: kv_collection / kv_embed / kv_search
   ▼
FFI 层
   │  json_in ──► serde_json ──► store::* ──► json_out (默认 64 KiB / 搜索 1 MiB)
   ▼
Store（进程内单例，OnceLock）
   ├── Db        → SqliteDb → SQLite (./database/*.db)
   ├── Embedder  → LlamaEmbedder → qwen3-embed GGUF
   └── IndexCache → turbovec（按集合缓存）
```

关键点：

- FFI 单例由 `ffi::store()` 中的 `OnceLock<Store>` 懒初始化；
- `Store` 内部持有 `Arc<dyn Db>`、`Arc<dyn Embedder>`、`IndexCache`；
- `Db` 与 `Embedder` 都是 trait，生产环境使用真实实现，测试注入 `TestDb` / `TestEmbedder`；
- `ensure_schema()` 在每个公开 store 操作开始时调用，用 `Mutex<bool>` 缓存初始化标志；并发首次调用可能重复执行，但建表语句均为 `IF NOT EXISTS`，种子写入也是幂等的。

## 4. 存储模型

### 4.1 元数据库 `kv.db`

`SqliteDb` 将数据库名映射到 `./database/<name>.db`；元数据库名为 `kv`，对应 `./database/kv.db`。

`kv_collection`：

| 列 | 类型 | 说明 |
| --- | --- | --- |
| `code` | TEXT PK | 集合编码 |
| `name` | TEXT | 展示名称 |
| `description` | TEXT | 描述 |
| `dim` | INTEGER | 向量维度，默认 1024 |
| `model` | TEXT | 向量模型，默认 `qwen3-embed` |
| `shard_max_mb` | INTEGER | 单分片阈值（MB），默认 16；`0` 表示不分片 |
| `index_min_rows` | INTEGER | 启用 turbovec 的最小行数，默认 0 |
| `state` | INTEGER | 集合状态，0/1/2 |
| `generation` | INTEGER | 写入代际，用于索引失效 |
| `sort` | INTEGER | 集合列表排序 |
| `created_at` / `updated_at` | DATETIME | 时间戳 |

`kv_shard`：

| 列 | 类型 | 说明 |
| --- | --- | --- |
| `id` | INTEGER PK | 自增主键 |
| `collection` | TEXT | 所属集合 |
| `shard_no` | INTEGER | 集合内的分片序号 |
| `path` | TEXT UNIQUE | 分片数据库名，如 `kv_plugin_0` |
| `row_count` | INTEGER | 缓存的记录数 |
| `size_bytes` | INTEGER | 缓存的字节数 |
| `state` | INTEGER | 0 活动、1 已封存、2 跳过（当前代码没有主动写入 2 的路径） |
| `created_at` / `updated_at` | DATETIME | 时间戳 |

索引：`idx_kv_shard_active(collection, state)`。

初始化时还会插入 4 个预置集合（`INSERT OR IGNORE`）：

| code | 名称 | 用途 | sort |
| --- | --- | --- | --- |
| `prompt` | 提示词 | system prompt 模板、规则与条目 | 10 |
| `plugin` | 插件能力 | 插件能力描述向量 | 20 |
| `skill` | 技能 | 技能正文向量 | 30 |
| `material` | 素材 | 素材内容文本向量 | 40 |

### 4.2 分片数据库 `kv_<collection>_<n>.db`

每个分片是一个独立 SQLite 文件，包含一张 `kv_record`：

| 列 | 类型 | 说明 |
| --- | --- | --- |
| `id` | INTEGER PK AUTOINCREMENT | 分片内自增 |
| `key` | TEXT NOT NULL | 记录键，`UNIQUE(key)` |
| `value` | TEXT | 值，默认空串 |
| `value_type` | TEXT | `text` 或 `json`，默认 `text` |
| `text` | TEXT | 用于向量化的文本 |
| `text_hash` | TEXT | `text` 的 SHA-256 |
| `meta` | TEXT | JSON 对象，默认 `{}` |
| `rank` | INTEGER | 业务排序，默认 0 |
| `dim` | INTEGER | 向量维度，0 表示无向量 |
| `vector` | BLOB | f32 小端字节序列 |
| `version` | INTEGER | 记录版本，默认 1 |
| `created_at` / `updated_at` | DATETIME | 时间戳 |

分片创建时额外建立 `text_hash`、`version` 索引，并尽力设置 `WAL`、`synchronous=NORMAL`、`auto_vacuum=INCREMENTAL`（连接按数据库名缓存，PRAGMA 设置在首次打开连接时生效）。

### 4.3 分片生命周期

1. 首次写入集合时，`ensure_active_shard` 查找 `state=0` 的最新分片；不存在则创建 `kv_<code>_<max_shard_no+1>`。
2. 每次批量写入后刷新被触碰分片的 `row_count` / `size_bytes`。
3. 若 `shard_max_mb > 0` 且活动分片大小达到阈值，`maybe_seal` 将其 `state` 置为 1，并创建新分片；新分片创建失败会回滚封存状态。
4. 读取时默认跳过 `state=2` 的分片；`rebuild("shards")` 会刷新除 `state=2` 以外所有分片的统计。
5. 硬删除集合时删除 `./database/<path>.db`、`-wal`、`-shm` 文件以及 `kv_shard` 行。

分片路径由 `shard_size_bytes` / `drop_shard_file` 硬编码为 `./database/{path}.db`。

## 5. 数据模型与校验

### 5.1 集合

`CollectionInput` 所有字段除 `code` 外均可省略；更新时省略字段保留旧值，新建时使用默认值。

集合编码规则：

- 非空；
- 首字符为小写 ASCII 字母；
- 后续只允许小写字母、数字、`_`、`-`；
- 长度不超过 64 字节。

参数校验：

- `dim` 在 1..=65536；
- `model` 非空；
- `shard_max_mb >= 0`；
- `index_min_rows >= 0`；
- `state` 为 0、1 或 2；
- 集合已存在且含有记录时，不允许修改 `dim`。

`KvError::conflict`（409100）已定义但当前代码路径未使用：`put_collection` 对已存在集合执行更新而不是报冲突。

### 5.2 记录

键规则：

- 长度 1..=128 字节；
- 首字符为 ASCII 字母或数字；
- 后续允许字母、数字、`.`、`_`、`:`、`-`。

大小限制：

| 字段 | 上限 |
| --- | --- |
| `value` | 256 KiB |
| `text` | 64 KiB |
| `meta`（序列化后） | 8 KiB |
| 单次批量记录数 | 500 |
| `page_size`（集合 `list`） | 1..=100 |
| `top_k` | 1..=100（内部默认 5） |
| `candidate_keys`（仅精确扫描路径） | 500 |

`value_type` 只接受 `text` 与 `json`；当 `value_type=json` 且值非空时，写入前会做 JSON 语法校验。

`rank` 语义：正数按升序参与排序；`0` 与负数视为“未排名”，统一排在最后。列表排序键为 `(rank > 0 ? 0 : 1, rank, key)`。

`state` 语义（按当前实现）：

- `state=0`：可写、可检索；
- `state!=0`：`put_records` / `embed_records` 拒绝写入（400605）；
- `state=2`：`search` 额外拒绝检索；`state=1` 仍可检索。

## 6. 写入路径

记录写入当前不通过 FFI 暴露；以下为 `store` 层实现，供内部流程或 Rust API 使用。

### 6.1 批量 put

`put_records(store, collection, items)` 的流程：

1. `ensure_schema`；
2. 读取集合并校验可写状态；
3. 校验批量大小，确保活动分片存在；
4. 对每条记录执行 `put_one`；
5. 刷新被触碰分片的统计；
6. 只要有记录写入成功就 `bump_generation`（自增集合并清空索引缓存）；
7. 检查是否需要封存分片。

`put_one` 的语义：

1. 校验 `key`；
2. 按分片顺序查找已有记录（跨分片，`LIMIT 1`）；
3. 若提供 `if_version` 且与现有 `version` 不一致，返回 409101；
4. 未提供的字段继承旧值；新记录使用默认值；
5. 校验 `value`、`value_type`、`meta` 大小；
6. `text`：
   - 显式传空串会清空 `text`、`text_hash`、`vector`、`dim`；
   - 非空文本会写入 `text` 并重算 SHA-256；
   - 显式传入 `text_hash` 时直接覆盖计算结果（见第 13 节注意事项）；
7. 向量：
   - 显式传入 `vector`（hex 字符串或数字数组）时，做 L2 归一化并校验维度必须等于集合 `dim`；
   - 未传 `vector` 且文本非空，并且满足 `force=true`、当前无向量、或 `text_hash` 已变化之一时，调用嵌入器重新生成；
   - 嵌入维度不匹配或嵌入失败时，记录仍写入，但 `vector=NULL`、`dim=0`，并在返回的 `errors` 中报告（计为 `written` + 错误项）；
8. 若字段全部未变化且没有嵌入错误，返回 `skipped`；
9. 否则版本号加 1（新记录为 1），使用 `INSERT ... ON CONFLICT(key) DO UPDATE` 写入所在分片。

请求中的 `dim` 字段会被解析进 `PutItem`，但当前实现未使用它做校验，实际以集合 `dim` 为准。

批量结果：

```json
{
  "written": 2,
  "skipped": 0,
  "failed": 1,
  "errors": [{"key": "k", "code": 400602, "message": "..."}],
  "model": "qwen3-embed",
  "dim": 1024
}
```

### 6.2 批量删除

`delete_records`：

- 批量上限 500；
- 在所有分片中查找目标键；
- `delete_vector_only=false`：删除整行；
- `delete_vector_only=true`：保留记录，清空 `dim`、`vector`、`text_hash`（保留 `text`，后续可重新嵌入）；
- 刷新分片统计；
- 有删除发生时 `bump_generation`；
- 返回 `deleted`、`requested`、`missing`。

### 6.3 补向量

`embed_records(store, collection, keys?, limit?, offset?, force?)` 保留给内部流程和测试；FFI 的 `embed` 已改为 6.4 的文本组 upsert。

1. 集合必须存在且 `state=0`；
2. 扫描所有分片中 `text != ''` 的记录；
3. 计算当前 `text` 的 SHA-256，若 `force`、无向量或旧 `text_hash` 不一致，则加入待处理队列；
4. 按 `offset` / `limit` 截取待处理队列；
5. 逐条嵌入、归一化、校验维度，成功后更新 `vector`、`dim`、`text_hash`；
6. 有成功处理时递增 `generation`。

返回值中的 `skipped` 等于“扫描到的总记录数 − 进入待处理队列的记录数”，不包括被 `offset` / `limit` 跳过的数量。

### 6.4 文本组 upsert

`upsert_texts(store, collection, id, texts)`：

1. 校验集合编码和 `id`（`id` 不能包含 `:`）；`texts` 最多 500 条、单条 ≤64 KiB；
2. 集合不存在时按嵌入器的 `dim` / `model` 自动创建，其余使用集合默认值；
3. 集合 `state != 0` 或 `dim` 与嵌入器不一致时拒绝；
4. 删除所有 key 以 `{id}:` 开头的旧记录；
5. 每条文本写入 `{id}:{index}`，`value` 和 `text` 均为文本内容，并生成向量；
6. 返回 `deleted`、`written`、`skipped`、`failed`、`errors`、`model`、`dim`、`elapsed_ms`。

删除与写入是顺序执行、非事务的；写入失败时旧组已经被删除。

## 7. 读取

记录读取当前不通过 FFI 暴露；以下为 `store` 层实现，供内部流程或 Rust API 使用。

### 7.1 get

`get_records(store, collection, keys, with_vector)`：

- 批量上限 500；
- 对每个分片执行一次 `key IN (...)` 查询；
- 结果按请求 `keys` 的顺序输出，未找到的键进入 `missing`；
- `with_vector=false` 时 SQL 不读取 `vector` 列，避免大集合查询结果过大；
- `with_vector=true` 时向量以十六进制字符串返回。

`to_json` 输出字段：`key`、`value_type`、`version`、`rank`、`dim`、`has_vector`、`text_hash`、`created_at`、`updated_at`；`with_value=true` 时增加 `value`、`meta`；`with_vector=true` 时增加十六进制 `vector`。

## 8. 文本向量化

`src/utils/embedding.rs`：

- 默认模型路径 `./models/qwen3-embed/qwen3-embedding-0.6.gguf`，可用 `KV_EMBED_MODEL` 覆盖；
- 模型在首次使用时懒加载，`LlamaBackend`、`LlamaModel` 和上下文池被泄漏为 `'static`；
- `OnceLock<Result<Engine, String>>` 保证只初始化一次，失败结果会被缓存；
- 默认创建 `min(CPU 核心数, 4)` 个 `LlamaContext`，可用 `KV_EMBED_THREADS` 覆盖；
- 每次嵌入从上下文池轮询一个 context，多个请求可以并行解码；
- 上下文长度 2048，开启 embeddings；长文本按 token 截断；
- 流程：tokenize → 清空 KV cache → `LlamaBatch` → `decode` → 读取 sequence 0 的 embedding；
- 输出做 L2 归一化，并校验维度必须为 1024。

`Embedder` trait 提供 `model()`、`dim()`、`embed()`，测试用确定性 `TestEmbedder` 替代。`upsert_texts` 会按 `KV_EMBED_THREADS` 拆分文本，并行嵌入后再删除旧组并写入数据库。

## 9. 向量检索

`search(store, collection, query, top_k, min_score, candidate_keys?)`：

1. 集合 `state=2` 时拒绝检索；
2. 校验查询向量维度并对查询向量做 L2 归一化；
3. 用 `kv_shard.row_count` 估算总行数；
4. 如果 `index_min_rows <= rows`，尝试构建 / 命中 turbovec 索引：
   - 构建时读取所有非空向量，维度必须与集合一致；
   - `dim % 8 != 0` 或集合为空时不建索引；
   - `turbovec::IdMapIndex` 使用 4 bit 量化；
   - 缓存项包含 `generation`、`keys`、`ranks`、`index`；
   - `generation` 不匹配时重建；
5. 索引可用时走 `cached_search`：
   - 取 `top_k * 2` 个候选；
   - 按 key 去重并保留最高分；
   - 应用 `candidate_keys` 过滤与 `min_score` 过滤；
6. 否则走 `exact_scan`：
   - 逐分片按 `id` 分页读取（每页 5 条），避免单次响应过大；
   - 解析十六进制向量、校验 `dim`、计算点积；
   - `candidate_keys` 超过 500 时直接报错；
7. 排序：`score` 降序 → `rank`（正数升序、未排名置后）→ `key`；
8. 截断到 `top_k`。

查询向量来源（FFI 层）：

- 只接受 `query` 文本，调用嵌入器生成查询向量；
- 未提供或为空白时返回 400603；
- `vector` 参数不再支持，出现时返回 400603。

相似度为点积；由于写入与查询向量均已 L2 归一化，数值上等价于余弦相似度。

索引缓存只存在于进程内，重启后首次检索会按需重建；`generation` 在每次写入 / 删除 / 补向量后自增，因此缓存会通过 `bump_generation` 主动失效。

## 10. Prompt 子系统

`src/utils/prompt.rs` 已移除；当前版本不再生成默认 prompt 记录，也不提供 prompt 组装函数。`prompt` 预置集合仍由 schema 创建，但不会自动写入种子记录，可由宿主或内部流程维护。

## 11. FFI 接口

### 11.1 通用约定

Rust 导出的实际符号为：

- `kv_collection`
- `kv_embed`
- `kv_search`

README 中简写为 `kv_*`；该库是底层搜索库，由其它库通过 C ABI 直接调用，不提供 HTTP 路由。记录 CRUD 由 `kv_record` 暴露给宿主；`store::record` 同时作为内部存储层保留。

C 签名：

```c
int kv_xxx(const char *json_in, char *json_out);
```

- `json_in` 为 NUL 结尾的 UTF-8 JSON；空字符串按 `{}` 处理；
- `json_out` 由调用方提供；`kv_search` 至少 1 MiB，其余接口至少 64 KiB；
- 返回值：`0` 成功写入响应；`-1` `json_out` 为空；`-2` 响应超过对应上限；
- 业务错误通过 JSON 中的 `code` 表达。

成功响应：

```json
{"code": 200, "data": {...}, "msg": "success"}
```

错误响应：

```json
{"code": 400601, "data": {}, "msg": "invalid key: ..."}
```

除特别说明外，请求中的 `action` 均有默认值。

### 11.2 `kv_collection`

集合的创建、更新、删除由内部代码维护，不通过 FFI 暴露。

| action | 说明 |
| --- | --- |
| `list`（默认） | 集合列表，支持 `page`、`page_size`（默认 1/20，`page_size` 限制 1..=100） |
| `stats` | 统计信息；可选 `collection` 限定单个集合 |

请求示例：

```json
{"action":"list","page":1,"page_size":20}
{"action":"stats","collection":"plugin"}
```

`stats` 返回：

```json
{
  "collections": [
    {"code":"plugin","rows":0,"shards":0,"vectors":0,"size_bytes":0,"generation":0,"index":"none"}
  ],
  "totals": {"collections":4,"shards":0,"rows":0,"vectors":0,"size_bytes":0},
  "index": {"cached":0,"stale":0}
}
```

单集合 `index` 状态：`fresh`（缓存命中）、`stale`（有数据但未缓存）、`none`。

### 11.3 `kv_embed`

| action | 说明 |
| --- | --- |
| `embed`（默认） | 按 `collection` + `id` + `texts` 替换文本组并向量化；集合不存在时自动创建 |
| `rebuild` | 维护操作，`target` 为 `index`（默认）/ `shards` / `text_hash` |

`embed` 请求：

```json
{"action":"embed","collection":"plugin","id":"uuid-1","texts":["文字内容1","文字内容2"]}
```

- 删除所有 key 以 `{id}:` 开头的旧记录；
- 每条文本写入 `{id}:{index}`，`value` 和 `text` 均为文本内容；
- 空 `texts` 只清空该 id；
- 返回 `collection`、`id`、`deleted`、`written`、`skipped`、`failed`、`errors`、`model`、`dim`、`elapsed_ms`。

`rebuild` 行为：

- `index`：清空集合索引缓存；`force=true` 时立即重建；
- `shards`：刷新所有非损坏分片的 `row_count` / `size_bytes`；
- `text_hash`：按当前 `text` 重算所有记录的 `text_hash`。

`rebuild` 返回 `collection`、`action`、`rebuilt`、`processed`、`elapsed_ms`。

### 11.4 `kv_search`

该入口没有 `action`，直接执行检索。

请求字段：

| 字段 | 说明 |
| --- | --- |
| `collection` | 必填 |
| `query` | 查询文本，必填 |
| `top_k` | 默认 5，限制 1..=100 |
| `min_score` | 最低分数，默认 0.0 |
| `candidate_keys` | 候选键过滤 |
| `with_value` | 为 true 时补充 `value`、`value_type`、`meta` |

`vector` 参数不再支持；出现时返回 `400603`。

响应：

```json
{
  "collection": "plugin",
  "model": "qwen3-embed",
  "dim": 1024,
  "query": "..." ,
  "top_k": 5,
  "list": [{"key":"k1","score":0.93,"rank":0}]
}
```

## 12. 错误码

| code | 含义 | 触发位置 |
| --- | --- | --- |
| 400100 | `json_in` 为空指针 | FFI 公共层 |
| 400101 | 请求不是 UTF-8 | FFI 公共层 |
| 400102 | JSON / 反序列化错误、未知 action、非法分页/数量参数 | FFI 公共层、通用请求校验 |
| 400600 | 未知集合 | `get_collection` |
| 400601 | 非法 key | 记录键校验 |
| 400602 | 非法向量（格式、空、NaN/Inf、维度不匹配） | 向量解析与校验 |
| 400603 | 非法检索（缺少 query、不支持的 vector、candidate 超限） | 检索 |
| 400604 | 非法集合参数（编码、dim、model、state 等） | 集合校验 |
| 400605 | 集合只读/禁用 | 写入校验 |
| 400606 | 值过大 | 记录校验 |
| 400607 | 非法 value_type | 记录校验 |
| 400608 | 非空集合未硬删除 | `delete_collection` |
| 409101 | 版本冲突 | `if_version` 校验 |
| 500600 | 嵌入失败 | 向量化 |
| 500601 | 数据库调用失败 | `Db` 适配层 |
| 500602 | 分片创建失败 | 分片层 |
| 500603 | 索引构建失败 | turbovec 缓存 |

SQLite 错误统一转为 500601。

部分错误码（例如 400604、400606、400607、400608、409101）只在内部集合/记录操作中产生，不通过当前 FFI 暴露；对外错误码见 [`ffi.md`](ffi.md)。

## 13. 实现注意事项

以下行为来自当前实现，使用或改造时需要留意：

1. **FFI 入口范围**：当前只导出 `kv_collection` / `kv_embed` / `kv_search`；记录 CRUD 不通过 FFI 暴露。
2. **索引路径的候选过滤**：`candidate_keys` 只在精确扫描路径检查 500 上限；turbovec 路径先取 `top_k * 2` 再过滤，候选集较小时可能返回少于 `top_k` 的结果。
3. **显式 `text_hash`**：请求可直接覆盖文本哈希；若传入与文本不匹配的值，后续增量嵌入会认为无需更新。
4. **`dim` 请求字段**：记录写入不再走 FFI；`PutItem.dim` 已移除。
5. **无向量写入**：嵌入失败不会回滚记录，记录以 `vector=NULL` 写入并在 `errors` 中报告；调用方需要检查 `errors` 或后续执行 `embed`。
6. **响应上限**：`kv_search` 为 1 MiB，其余 FFI 接口为 64 KiB；`get` 已按需查询向量列来降低超限风险，但大 `value` 或 `with_vector=true` 仍可能触发 C 返回值 `-2`。
7. **并发**：`Store` 是进程内单例；schema 初始化、索引缓存、嵌入引擎分别用锁保护。记录写入没有跨分片事务，并发写同一 key 时依赖 `UNIQUE(key)` 与后写覆盖。
8. **文件路径约定**：分片文件固定放在 `./database/` 下；`SqliteDb` 按数据库名映射路径。
9. **`run_with_large_stack`**：`utils/threading.rs` 提供了 64 MiB 栈的工作线程封装，但当前没有调用点。
10. **集合状态**：代码只明确区分 `state=0` 可写与 `state=2` 不可检索；`state=1` 的写入会被拒绝，但检索仍允许。

## 14. 构建、测试与发布

测试原始 JSON 输出到 `target/`，Markdown 分析存放在 `docs/`，索引见 [`reports.md`](reports.md)。

### 14.1 本地构建

```bash
# qwen3-embed 需要 libclang；turbovec / llama.cpp 需要 CMake 与 MSVC（Windows）
LIBCLANG_PATH="C:\Program Files\LLVM\bin" cargo build --release
```

### 14.2 测试

```bash
cargo test
```

测试使用内存 SQLite 适配器 `TestDb` 与确定性 `TestEmbedder`，不依赖外部数据库服务或 GGUF 模型。

| 文件 | 内容 |
| --- | --- |
| `tests/store.rs` | schema 种子、集合生命周期、记录 CRUD、文本组 upsert、嵌入与索引缓存、版本冲突、只读集合、rank 排序、rebuild |
| `tests/smoke.rs` | 端到端：schema → 建集合 → 1000 条写入 → 读取 → 冷/热检索 → 补向量 → 统计 → rebuild → 删除；原始报告写入 `target/kv_smoke_timing.json` |
| `tests/search_dataset.rs` | 1000 条语料、100 条相关查询和 10 条无关查询；原始报告写入 `target/search_dataset_report.json` |
| `tests/qwen_embed_5.rs` | 真实 qwen3-embed 的 5 条文本并行嵌入与写入；原始报告写入 `target/qwen_embed_5_timing.json` |
| `tests/qwen_embed_20.rs` | 真实 qwen3-embed 的 20 条文本并行嵌入与写入；原始报告写入 `target/qwen_embed_20_timing.json` |
| `tests/qwen_smoke.rs` | 真实 qwen3-embed + turbovec 冒烟，默认 `#[ignore]`；原始报告写入 `target/qwen_smoke_timing.json` |

真实模型冒烟：

```bash
KV_EMBED_MODEL="D:/codes/github/funxdata/sys/kv_lib/models/qwen3-embed/qwen3-embedding-0.6.gguf" \
  cargo test --test qwen_smoke -- --ignored
```

端到端 FFI 检查可以指向真实数据库动态库：

```powershell
$env:KV_DB_DIR = "D:\path\to\database"
```

### 14.3 环境变量

| 变量 | 默认值 | 说明 |
| --- | --- | --- |
| `KV_DB_DIR` | `./database` | SQLite 数据库目录 |
| `KV_EMBED_MODEL` | `./models/qwen3-embed/qwen3-embedding-0.6.gguf` | 嵌入模型路径 |
| `KV_EMBED_THREADS` | `min(CPU 核心数, 4)` | 嵌入上下文/并行线程数 |

### 14.4 发布

`.github/workflows/dytes-release.yml`：

- 触发条件：推送 `v*` tag 或手动 `workflow_dispatch`；
- 校验 tag 版本与 `dytes.json` 的 `version` 一致；
- 根据 `dytes.json` 的 `platform-exports` 生成平台矩阵；
- 根据仓库文件选择 `cargo` / `cmake` / `deno` 构建方式（当前为 `cargo`）；
- 在对应平台执行 `cargo build --release`，再通过 `dytescn/dytes@v0.1.12` 发布产物。

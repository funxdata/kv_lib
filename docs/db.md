# kv_lib 数据结构

> 基于当前代码（版本 `0.1.5`）整理，整理日期 2026-11-11。
> 对外接口见 [`ffi.md`](ffi.md)，整体实现见 [`design.md`](design.md)。

## 1. 总览

`kv_lib` 使用 SQLite 存储，分为两类数据库：

```text
database/
├── kv.db                      # 元数据库：集合与分片登记
├── kv_plugin_0.db             # plugin 集合的第 0 个分片
├── kv_skill_0.db              # skill 集合的第 0 个分片
└── kv_material_0.db           # material 集合的第 0 个分片
```

- **元数据库** `kv`：保存集合定义 `kv_collection` 与分片登记 `kv_shard`，数据量很小；
- **分片数据库** `kv_<collection>_<shard_no>`：保存该集合的记录 `kv_record`，记录和向量都在这里；
- `SqliteDb` 按数据库名映射到 `./database/<name>.db`；分片文件默认位于 `./database/`。

数据层级：

```text
Collection (kv_collection)
  └── Shard 0..N (kv_shard)
        └── Record 0..N (kv_record)
              ├── value / value_type
              ├── text / text_hash
              ├── meta
              └── vector / dim
```

## 2. 元数据库 `kv.db`

### 2.1 `kv_collection`

> 当前版本不导出集合创建/更新/删除 FFI；这些操作由内部代码维护。

集合定义。

| 列 | 类型 | 默认值 | 约束 | 说明 |
| --- | --- | --- | --- | --- |
| `code` | TEXT | — | PRIMARY KEY NOT NULL | 集合编码，全局唯一 |
| `name` | TEXT | `''` | NOT NULL | 展示名称 |
| `description` | TEXT | `''` | NOT NULL | 描述 |
| `dim` | INTEGER | `1024` | NOT NULL | 向量维度，1..=65536 |
| `model` | TEXT | `'qwen3-embed'` | NOT NULL | 声明的嵌入模型 |
| `shard_max_mb` | INTEGER | `16` | NOT NULL | 分片阈值（MB）；`0` 表示不分片 |
| `index_min_rows` | INTEGER | `0` | NOT NULL | 启用 turbovec 的最小行数 |
| `state` | INTEGER | `0` | NOT NULL | 集合状态：0 可写、非 0 拒绝写入、2 拒绝搜索 |
| `generation` | INTEGER | `0` | NOT NULL | 写入代际，用于索引缓存失效 |
| `sort` | INTEGER | `0` | NOT NULL | 集合列表排序 |
| `created_at` | DATETIME | `CURRENT_TIMESTAMP` | NOT NULL | 创建时间 |
| `updated_at` | DATETIME | `CURRENT_TIMESTAMP` | NOT NULL | 更新时间 |

集合 `code` 规则：

- 长度 1..=64 字节；
- 首字符为小写 ASCII 字母；
- 后续只允许小写字母、数字、`_`、`-`。

集合状态按当前实现：

| state | 写入 | 读取/搜索 | 说明 |
| --- | --- | --- | --- |
| `0` | 允许 | 允许 | 正常状态 |
| `1` | 拒绝（400605） | 允许 | 只读/封存语义 |
| `2` | 拒绝（400605） | 拒绝搜索（400605） | 禁用语义 |

`model` 字段目前只作为元数据保存；实际嵌入固定使用全局 qwen3-embed（1024 维）。文本写入前会校验集合 `model` / `dim` 与嵌入器一致，不匹配时返回错误。

### 2.2 `kv_shard`

分片登记表。

| 列 | 类型 | 默认值 | 约束 | 说明 |
| --- | --- | --- | --- | --- |
| `id` | INTEGER | 自增 | PRIMARY KEY AUTOINCREMENT | 分片主键 |
| `collection` | TEXT | — | NOT NULL | 所属集合 `code` |
| `shard_no` | INTEGER | — | NOT NULL | 集合内分片序号，从 0 开始 |
| `path` | TEXT | — | NOT NULL UNIQUE | 分片数据库名，如 `kv_plugin_0` |
| `row_count` | INTEGER | `0` | NOT NULL | 缓存的记录数 |
| `size_bytes` | INTEGER | `0` | NOT NULL | 缓存的字节数 |
| `state` | INTEGER | `0` | NOT NULL | 0 活动、1 已封存、2 跳过 |
| `created_at` | DATETIME | `CURRENT_TIMESTAMP` | NOT NULL | 创建时间 |
| `updated_at` | DATETIME | `CURRENT_TIMESTAMP` | NOT NULL | 更新时间 |

额外约束与索引：

- `UNIQUE(collection, shard_no)`：同一集合内分片号唯一；
- `path` 全局唯一；
- `idx_kv_shard_active(collection, state)`：按集合和状态查找活动分片。

分片状态：

| state | 语义 | 当前代码行为 |
| --- | --- | --- |
| `0` | 活动分片 | 新记录写入此分片 |
| `1` | 已封存 | 超过 `shard_max_mb` 后设置；已有记录仍可更新/删除 |
| `2` | 跳过 | 读取时默认过滤；当前代码没有主动写入 2 的路径 |

`row_count` / `size_bytes` 是缓存值，由写入、删除、`rebuild("shards")` 刷新；外部直接修改数据库时可能滞后。`size_bytes` 优先取 `./database/<path>.db` 的文件大小，取不到时回退 `PRAGMA page_count * page_size`。

### 2.3 预置集合

初始化时通过 `INSERT OR IGNORE` 写入：

| code | name | description | sort |
| --- | --- | --- | --- |
| `prompt` | 提示词 | system prompt 模板、规则与提示词条目 | 10 |
| `plugin` | 插件能力 | 插件能力描述向量 | 20 |
| `skill` | 技能 | 技能正文向量 | 30 |
| `material` | 素材 | 素材内容文本向量 | 40 |

`prompt` 集合为预置集合，但当前版本不再自动写入 prompt 种子记录；如需使用，由宿主或内部流程自行维护。

## 3. 分片数据库 `kv_<collection>_<shard_no>.db`

### 3.1 `kv_record`

> 当前版本不导出记录 CRUD FFI；`kv_record` 由内部流程或宿主直接写入维护。
> 文本组 upsert 使用的 key 约定为 `{id}:{index}`；替换同一个 `id` 时按 `{id}:` 前缀删除旧记录。

| 列 | 类型 | 默认值 | 约束 | 说明 |
| --- | --- | --- | --- | --- |
| `id` | INTEGER | 自增 | PRIMARY KEY AUTOINCREMENT | 分片内自增主键 |
| `key` | TEXT | — | NOT NULL，`UNIQUE(key)` | 记录键，分片内唯一 |
| `value` | TEXT | `''` | NOT NULL | 业务值 |
| `value_type` | TEXT | `'text'` | NOT NULL | `text` 或 `json` |
| `text` | TEXT | `''` | NOT NULL | 用于向量化的文本 |
| `text_hash` | TEXT | `''` | NOT NULL | `text` 的 SHA-256 十六进制 |
| `meta` | TEXT | `'{}'` | NOT NULL | JSON 对象文本 |
| `rank` | INTEGER | `0` | NOT NULL | 业务排序字段 |
| `dim` | INTEGER | `0` | NOT NULL | 向量维度；0 表示无向量 |
| `vector` | BLOB | NULL | — | f32 小端字节序列 |
| `version` | INTEGER | `1` | NOT NULL | 记录版本，每次写入 +1 |
| `created_at` | DATETIME | `CURRENT_TIMESTAMP` | NOT NULL | 创建时间 |
| `updated_at` | DATETIME | `CURRENT_TIMESTAMP` | NOT NULL | 更新时间 |

索引：

- `UNIQUE(key)`：分片内唯一；
- `idx_kv_record_hash(text_hash)`；
- `idx_kv_record_ver(version)`。

**注意：唯一约束只在单个分片内生效。** 跨分片不保证 `key` 全局唯一；写入时先扫描所有分片查找同名 key，因此正常 API 路径会更新已有分片中的记录，但并发或外部直写可能产生跨分片重复。

### 3.2 向量存储格式

- 列类型：SQLite `BLOB`；
- 内容：`f32` 小端字节序列，长度 `dim * 4`；
- SQL 写入：`X'<hex>'`；
- SQL 读取：`hex(vector)`，再解码为 `Vec<f32>`；
- 维度要求：写入时归一化后长度必须等于集合 `dim`；
- 文本生成：qwen3-embed 输出 1024 维并做 L2 归一化；
- 手工写入：API 接受十六进制字符串或数字数组，内部同样做 L2 归一化。

`Record::to_json` 在 `with_vector=true` 时把向量编码为十六进制字符串返回；默认不读取 `vector` 列，以降低大集合的查询结果体积。

### 3.3 文本与哈希

- `text` 是向量化输入，不是 `value` 的副本；
- `text` 非空时，写入会计算 `sha256_hex(text)` 存入 `text_hash`；
- 增量嵌入通过比较 `text_hash` 判断文本是否变化；
- `text` 允许为空；为空时 `vector` 通常为 `NULL`、`dim=0`；
- API 可显式传入 `text_hash`；与 `text` 不匹配时写入会返回错误。

### 3.4 记录大小限制

| 项 | 限制 |
| --- | --- |
| `key` | 1..=128 字节；首字符为 ASCII 字母或数字；后续允许字母、数字、`.`、`_`、`:`、`-` |
| `value` | ≤ 256 KiB |
| `text` | ≤ 64 KiB |
| `meta`（序列化后） | ≤ 8 KiB |
| `value_type` | `text` 或 `json`；`json` 且非空时必须能解析为 JSON |
| 单次批量记录数 | ≤ 500 |

### 3.5 `rank` 排序语义

`rank` 通过 `get` 返回，并在 `search` 中作为同分排序键（分数优先）。

设计语义：

- `rank > 0`：参与排名，数值越小越靠前；
- `rank = 0` 或负数：视为未排名，统一排在已排名记录之后；
- 未排名记录之间按 `key` 升序。

## 4. 分片生命周期

1. **初始化**：`ensure_schema` 创建 `kv_collection`、`kv_shard`，插入预置集合，并执行迁移；
2. **创建分片**：首次写入集合时，`ensure_active_shard` 查找 `state=0` 的最大分片；不存在则创建 `kv_<code>_<max_shard_no+1>`；
3. **建表**：新分片创建 `kv_record`、`text_hash` / `version` 索引，并尽力设置 `WAL`、`synchronous=NORMAL`、`auto_vacuum=INCREMENTAL`；
4. **刷新统计**：写入/删除后刷新分片的 `row_count`、`size_bytes`；
5. **封存**：`shard_max_mb > 0` 且活动分片大小达到阈值时，将其 `state` 置 1，并创建新分片；新分片创建失败会回滚封存状态；
6. **删除集合**：非空集合必须 `hard=true`；删除分片文件（`.db`、`-wal`、`-shm`）和 `kv_shard` / `kv_collection` 元数据；
7. **索引失效**：有写入、删除或补向量时 `generation + 1`，搜索缓存按 generation 失效。

## 5. 初始化与迁移

### 5.1 初始化

`Store::ensure_schema` 在每个公开 store 操作开始时调用，使用 `Mutex<bool>` 缓存初始化标志。建表语句均为 `IF NOT EXISTS`，并发首次调用可能重复执行，但结果幂等。

### 5.2 迁移

当前只有一项迁移：

- 检查每个已登记分片的 `PRAGMA table_info(kv_record)`；
- 若缺少 `rank` 列，执行：
  ```sql
  ALTER TABLE kv_record ADD COLUMN rank INTEGER NOT NULL DEFAULT 0
  ```

没有 schema 版本表；后续字段/索引变更需要继续叠加迁移逻辑。详见 `issues/019`。

## 6. 统计口径

`stats` 返回的字段与数据来源：

| 字段 | 来源 |
| --- | --- |
| `rows` | `kv_shard.row_count` 之和（缓存值） |
| `shards` | `kv_shard` 行数 |
| `vectors` | 对每个非 `state=2` 分片执行 `COUNT(*) WHERE vector IS NOT NULL` |
| `size_bytes` | `kv_shard.size_bytes` 之和（缓存值） |
| `generation` | `kv_collection.generation` |
| `index` | `fresh`（索引缓存命中）、`stale`（有数据但未缓存）、`none` |

由于 `rows` / `size_bytes` 来自缓存，且 `vectors` 实时统计，外部直写数据库后两者可能不一致。

## 7. 相关限制与问题

数据结构层面的已知问题：

- 跨分片 `key` 没有全局唯一约束；
- `dim` 允许 1..=65536，但精确扫描按页面读取，高维向量可能产生较大的查询结果；
- 删除分片文件失败会返回错误，不再静默忽略。

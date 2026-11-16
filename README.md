# kv_lib

Generic **key-value store with vector search** for Piksel / cyctron.
Compiled as a Rust `cdylib` and exposed as the `kv_collection`, `kv_embed`, `kv_search` C ABI symbols for other libraries.

| Item | Value |
| --- | --- |
| Version | 0.1.5 |
| Crate type | `cdylib` + `rlib` |
| Artifact | `kv_lib.dll` / `kv_lib.so` / `kv_lib.dylib` |
| Storage | `database/kv.db` + `database/kv_<collection>_<n>.db` |
| Internal dependency | `rusqlite` (bundled SQLite) |
| Vector runtime | `llama-cpp-2` + qwen3-embed (text → vector); `turbovec` (indexed search) |

## Features

- Collections with per-collection `dim`, `model`, shard size and index threshold;
- Records keyed by `collection + key`, with `value`, `value_type`, `text`, `meta`, `rank`, `version`;
- `rank` is a business ordering field: lower values come first among equal search scores,
  and `0` means unranked (sorted last);
- `text_hash` / SHA-256 idempotency: unchanged text is skipped, changed text is re-embedded;
- Sharded storage: a collection rolls to a new shard when the active file exceeds `shard_max_mb`;
- Vector search: qwen3-embed (1024-dim, L2-normalized) + `turbovec` index cached per collection
  and invalidated by collection generation;
- 4 FFI symbols: `kv_collection`, `kv_embed`, `kv_record`, `kv_search`.

## Building

```bash
# qwen3-embed needs libclang; turbovec and llama.cpp need CMake / MSVC
LIBCLANG_PATH="C:\Program Files\LLVM\bin" cargo build --release
```

The default model is `./models/qwen3-embed/qwen3-embedding-0.6.gguf`; override it with
`KV_EMBED_MODEL` when the model is installed elsewhere. `KV_EMBED_THREADS` controls
the embedding context pool (default `min(CPU cores, 4)`). `kv_embed` with `texts` and
`kv_search` with `query` use qwen3-embed automatically.

`turbovec` requires a dimension that is a positive multiple of 8. qwen3-embed uses 1024;
collections with other dimensions fall back to the exact scan.

SQLite database files are opened directly by `rusqlite` under `KV_DB_DIR`
(default `./database`).

## FFI

| Symbol | `action` | Purpose |
| --- | --- | --- |
| `kv_collection` | `list`（默认）/ `put` / `stats` | 集合列表、创建 / 更新与统计 |
| `kv_embed` | `embed`（默认）/ `rebuild` | 按 `id` 批量写入文本并向量化；`rebuild` 用 `target` 指定 `index` / `shards` / `text_hash` |
| `kv_record` | `list`（默认）/ `put` / `delete` / `get` | 宿主维护记录（`key` / `value` / `text` / `meta` / `rank`） |
| `kv_search` | — | 按 `query` 文本做相似度检索 |

集合通过 `kv_collection` 的 `put` 创建 / 更新；记录 CRUD 通过 `kv_record` 提供给宿主；
`kv_embed` 仍用于按 `id` 的文本组 upsert 与重建。

请求统一为 `{"action": "...", ...}`：

```json
{"action":"list","page":1,"page_size":20}
{"action":"stats","collection":"plugin"}
{"action":"embed","collection":"plugin","id":"uuid-1","texts":["文字内容1","文字内容2"]}
{"action":"rebuild","collection":"plugin","target":"index","force":false}
{"action":"put","collection":"chat_think","items":[{"key":"uuid:prompt:greeting","value":"问候|你好","text":"问候|你好","meta":{},"rank":1}]}
```

Request / response shapes are documented in
[`docs/ffi.md`](docs/ffi.md)
and the storage design in
[`docs/db.md`](docs/db.md).

## Testing

Markdown analysis reports are indexed in [`docs/reports.md`](docs/reports.md).

```bash
cargo test
```

The test suite uses an in-memory SQLite adapter (`TestDb`) and a deterministic `TestEmbedder`,
so it needs neither a running database service nor a GGUF model. It covers schema seeding, collection
lifecycle, record CRUD, embedding / search, cache invalidation, version
conflicts and rebuild actions.

For an end-to-end FFI check, point `KV_DB_DIR` at a writable directory:

```powershell
$env:KV_DB_DIR = "D:\path\to\database"
```

### Smoke timing

`tests/smoke.rs` runs the full KV lifecycle (schema → collection → 1,000 writes →
get → cold/warm search → vector repair → stats → rebuild → delete) with a 128-dim
deterministic embedder. Each stage is timed; raw JSON is written to
`target/kv_smoke_timing.json`, Markdown analysis to `docs/kv_smoke_timing.md`:

```bash
cargo test --test smoke -- --nocapture
```

The test also prints the per-stage table; it does not assert wall-clock thresholds,
so it stays stable on slow CI machines.

### Real-model smoke (qwen3-embed + turbovec)

`tests/qwen_smoke.rs` loads the real qwen3-embed GGUF and runs text → vector →
turbovec search, including cold and warm searches. It is ignored by default:

```bash
KV_EMBED_MODEL="D:/codes/github/funxdata/sys/kv_lib/models/qwen3-embed/qwen3-embedding-0.6.gguf" \
  cargo test --test qwen_smoke -- --ignored
```

The raw report is written to `target/qwen_smoke_timing.json`; Markdown analysis is
in `docs/qwen_smoke_timing.md`.

### Qwen 5-record embed timing

`tests/qwen_embed_5.rs` measures model load + context pool creation + parallel
embedding + database write for 5 texts:

```bash
cargo test --test qwen_embed_5 -- --ignored --nocapture
```

The raw report is written to `target/qwen_embed_5_timing.json`; Markdown analysis is
in `docs/qwen_embed_5_timing.md`.

### Qwen 20-record embed timing

`tests/qwen_embed_20.rs` measures the same path for 20 texts:

```bash
cargo test --test qwen_embed_20 -- --ignored --nocapture
```

The raw report is written to `target/qwen_embed_20_timing.json`; Markdown analysis is
in `docs/qwen_embed_20_timing.md`.

### Dataset benchmark

`tests/search_dataset.rs` loads the 1000-document corpus, 100 relevant queries
and 10 unrelated queries from `datasets/`. It uses a deterministic 1024-dim
`hash-embed` so thresholds and timings are repeatable:

```bash
cargo test --test search_dataset -- --nocapture
```

The raw report is written to `target/search_dataset_report.json`; Markdown analysis
is in `docs/search_dataset_report.md`.

## Storage layout

```text
database/
├── kv.db                 # kv_collection / kv_shard
├── kv_plugin_0.db        # plugin capability vectors
├── kv_skill_0.db         # skill vectors
└── kv_material_0.db      # material content vectors
```

`kv.db` holds only small metadata tables; records and vectors live in per-collection shards.

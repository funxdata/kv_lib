---
name: code-style
description: "kv_lib 项目的 Rust 代码规范。新增或修改模块、拆分 FFI 接口、重构 mod.rs、代码审查时使用。核心规则：1) src 下的 mod.rs 只允许模块声明与 pub use，不写任何代码；2) FFI 入口只做协议适配，复杂逻辑放到 utils（通用逻辑）或 store（领域逻辑）；3) src 中不得出现测试代码块，所有测试内容统一放到 tests 目录；4) 默认不要修改现有 FFI 契约；5) 默认不要修改 docs/db.md 的数据结构与 schema；6) 不在 src 下新增子目录。当用户提到代码规范、mod.rs、FFI 拆分、接口简化、重构分层、测试位置、修改 FFI、数据库设计、db.md、schema、目录结构时使用此技能。"
---

# kv_lib 代码规范

本规范适用于 `src/` 与 `tests/` 下的 Rust 代码。新增代码必须遵守；修改旧代码时，触碰到的部分应按规范收敛。所有测试代码必须位于 `tests/`，`src/` 只放实现。

## 规则一：`src` 中的 `mod.rs` 不写任何代码

`src/` 下所有 `mod.rs` 只承担模块树的组织职责，必须保持“零逻辑”。`tests/` 下的测试辅助模块（如 `tests/common/mod.rs`）不受此限。

### 允许的内容

```rust
// src/store/mod.rs
mod collection;
mod embed;
mod record;
mod schema;
mod shard;
mod stats;

pub use collection::{Collection, CollectionInfo, put_collection};
pub use embed::{EmbedResult, embed_records};
pub(crate) use record::rank_order;
pub use record::{PutItem, Record, put_records};
```

只允许：

- `mod` / `pub mod` / `pub(crate) mod` 声明；
- `pub use` / `pub(crate) use` 重导出；
- 模块级文档注释（`//!`）。

### 禁止的内容

以下内容一律不得出现在 `mod.rs`：

- `struct`、`enum`、`trait`、`type` 定义；
- `fn`、`impl`、`macro_rules!`；
- `const`、`static`；
- `use` 具体依赖（`pub use` 重导出除外）；
- `#[cfg(test)] mod tests` 及任何测试代码；
- 初始化逻辑、注册表、全局单例。

### 拆分方式

1. 共享类型/常量：新建同级的 `types.rs`、`constants.rs`，在 `mod.rs` 中声明并 `pub use`；
2. 实现逻辑：放到独立文件（如 `store.rs`、`handler.rs`），`mod.rs` 只声明；
3. 测试：统一放到项目根目录 `tests/`；`mod.rs` 及其他 `src/` 文件都不得包含 `#[cfg(test)] mod tests` 或测试辅助代码（见规则三）；
4. 新模块优先使用 `foo.rs` + `foo/` 目录的布局，而不是 `foo/mod.rs`；现有 `mod.rs` 迁移时保持声明与重导出不变，避免破坏调用方路径。

### 本仓库的整改目标

以下文件当前不符合规范，后续触碰时应优先拆分：

- `src/store/mod.rs`：当前只有模块声明与 re-export，符合规范；
- `src/ffi/mod.rs`：当前只有模块声明，公共处理已迁到 `src/ffi/handler.rs`；
- `src/utils/mod.rs`：当前只有 `mod` 声明，符合规范。

## 规则二：FFI 接口保持简单，复杂逻辑放 `utils`

`src/ffi/` 是协议适配层，不是业务实现层。每个 `kv_*` 入口只做四件事：

1. 读取 `json_in`，反序列化为请求结构；
2. 从请求中取出 `action` 和参数；
3. 调用 `store` / `utils` 中的函数；
4. 把结果或 `KvError` 写入 `json_out`。

### FFI 层允许的逻辑

- JSON 解析、字段提取、默认值与参数归一化；
- `action` 分发（简单的 `match`）；
- 调用下层函数；
- 响应序列化与错误码转换；
- 单行级别的条件判断（例如 `if code.is_empty()`）。

### FFI 层禁止的逻辑

- SQL 拼接、分片路由、批量循环、统计聚合；
- 向量十六进制编解码、归一化、维度校验；
- 嵌入调用、索引构建、缓存失效；
- 重试、事务、分页计算、文件操作；
- 超过约 30 行的处理函数；
- `unwrap()` / `expect()` / `panic!()`（错误必须转成 `KvError`）。

### 复杂逻辑的归属

- **通用、无领域状态的逻辑** → `src/utils/`：
  - 向量与十六进制：`utils/hex.rs`
  - JSON 响应与缓冲：`utils/cjson.rs`
  - 哈希：`utils/text_hash.rs`
  - 请求参数校验、分页归一化、动作解析等可复用工具，按职责新建 `utils/*.rs`
- **依赖集合、分片、记录、数据库的领域逻辑** → `src/store/`：
  - 例如 `put_records`、`search`、`stats`
- **FFI 公共适配逻辑**（`handle`、`parse`、`from_value`）→ `src/ffi/handler.rs` 或 `src/utils/`，不得留在 `ffi/mod.rs`。

判断标准：**能脱离 FFI 参数独立测试的逻辑，就不应写在 FFI 入口里。**

### 推荐结构

```text
src/ffi/
├── mod.rs          # 只有 mod / pub use
├── handler.rs      # 公共 handle、错误与响应适配
├── collection.rs   # kv_collection：参数 -> 调用 -> 响应
└── vector.rs       # kv_embed / kv_search
```

一个薄入口示例：

```rust
#[unsafe(no_mangle)]
pub extern "C" fn kv_collection(json_in: *const c_char, json_out: *mut c_char) -> c_int {
    handle(json_in, json_out, |store, body| {
        let request: Value = parse(body)?;
        match action_of(&request) {
            "list" => list_action(store, request),
            "stats" => stats_action(store, request),
            other => Err(KvError::bad_request(format!("unknown action: {other}"))),
        }
    })
}
```

每个 `*_action` 应只做参数提取和一次下层调用；如果它开始出现循环、SQL、向量处理，就应下沉到 `utils` 或 `store`。

## 规则三：`src` 不写测试，所有测试放 `tests/`

### 硬性要求

- `src/**/*.rs` 中不得出现：
  - `#[cfg(test)]`
  - `#[test]` / `#[tokio::test]` / 其他测试属性
  - `mod tests` 或测试专用模块
  - 测试 fixture、mock、`TestDb` / `TestEmbedder` 等辅助代码
- 所有测试内容统一放到项目根目录 `tests/`：
  - 集成测试：`tests/store.rs`、`tests/smoke.rs`、`tests/qwen_smoke.rs` 等；
  - 共享 fixture / mock：`tests/common/mod.rs`；
  - 测试报告、临时数据：写到 `target/` 或 `$TMPDIR`，不要写入 `src/`。
- `Cargo.toml` 的 `[dev-dependencies]` 属于测试依赖声明，可以保留。

### 为什么

- `src/` 只包含生产代码，编译库时不会把测试模块带进产物；
- 集成测试强制通过公开 API 使用库，能发现 API 设计问题；
- 测试辅助代码集中管理，避免每个模块重复造 fixture；
- `cargo test` 的测试目标清晰，`src` 与 `tests` 职责分离。

### 如何测试原本放在 `src` 里的逻辑

1. **优先通过公开 API**：用 `Store`、`store::*`、`search::*`、`utils::*` 的公开函数验证行为；
2. **纯工具函数**可以直接从 `tests/` 引用，例如 `use kv_lib::utils::hex;`；
3. **不要为了测试把私有函数改成 `pub`**；如果必须白盒测试，先判断该逻辑是否应该作为 `utils` 的公共工具（见规则二）；
4. **不要测试纯实现细节**（例如某个私有 SQL 列选择函数）；改为断言公开 API 的返回字段或行为；
5. 测试辅助类型放在 `tests/common/mod.rs`，通过 `mod common;` 引入，不要放回 `src/`。

### 现有违规与迁移

当前 `src/` 中仍有以下测试模块，触碰时应迁移：

| 文件 | 当前测试 | 迁移建议 |
| --- | --- | --- |
| `src/utils/hex.rs` | `encode` / `decode` / `normalize` 的单元测试 | 移到 `tests/hex.rs`，直接使用 `kv_lib::utils::hex` |
| `src/utils/search.rs` | `sort_hits` 的排序白盒测试 | 移到 `tests/search.rs`，通过公开的 `search` 行为验证；或由现有 `tests/store.rs` 的检索用例覆盖 |
| `src/store/record.rs` | `select_columns` 的列选择白盒测试 | 通过 `get_records` 的 `with_vector` 返回字段验证；不要直接测试私有函数 |

迁移时只移动/改写测试，不改变生产行为；每迁移一个文件就运行一次 `cargo test`。

### 验收

- `grep -rn '#\[cfg(test)\]\|#\[test\]\|mod tests' src` 无结果；
- 所有测试都在 `tests/` 下，`cargo test` 全部通过；
- 新增测试不需要修改 `src` 中任何函数的可见性；
- `tests/common/mod.rs` 集中存放 fixture，不散落在各测试文件。

## 规则四：默认不要修改现有 FFI 契约

`src/ffi/` 的公开契约视为稳定接口。除非用户在当前任务中明确要求修改 FFI，否则不得改动：

- 导出的 `#[unsafe(no_mangle)]` 符号：`kv_collection`、`kv_embed`、`kv_search`；
- C 签名、`json_in` / `json_out` 约定；
- `action` 集合、请求字段、响应字段；
- 错误码映射；
- 输出上限（`kv_search` 1 MiB，其余 64 KiB）；
- 既有行为（例如 `kv_search` 只接受 `query`，不接受 `vector`）。

允许的修改：在不改变上述契约的前提下修复内部实现、整理分层或补充测试。确实需要变更契约时，先说明原因、影响和兼容性，等待用户明确确认，并同步更新 `docs/ffi.md`。

## 规则五：默认不要修改 `docs/db.md` 的数据结构设计

`docs/db.md` 描述的是当前稳定的数据模型和存储设计。除非用户在当前任务中明确要求变更数据库设计，否则不得修改：

- `kv_collection`、`kv_shard`、`kv_record` 的字段、类型、默认值、约束和索引；
- 分片文件布局、命名、状态语义和迁移方式；
- 记录 key 约定（例如文本组的 `{id}:{index}`）；
- 字段大小、数量限制和 `generation` / `rank` 语义。

允许的修改：不改变数据模型的代码优化、查询性能调整和文档拼写修正。确实需要新增/删除列、索引、分片规则或改变 key 约定时，先停下说明迁移方案和影响，等待用户明确确认，再同步 `docs/db.md` 与迁移代码。

## 规则六：不要在 `src` 下新增子目录

`src` 的目录结构固定为：

```text
src/
├── lib.rs
├── ffi/
├── utils/
└── store/
```

- 不得在 `src` 根目录新增新的子目录；
- 不得在 `ffi/`、`utils/`、`store/` 内继续创建子目录；
- 新增模块使用现有目录中的 `.rs` 文件；
- 确需新增目录时，先说明理由、影响和替代方案，等待用户明确确认后再创建。

## 代码审查清单

提交前逐项检查：

- [ ] 本次修改是否向 `src` 下的 `mod.rs` 增加了 `struct` / `fn` / `impl` / `const` / 普通 `use`？
- [ ] 新增模块是否误用了 `mod.rs` 承载实现？
- [ ] `src/**/*.rs` 是否出现 `#[cfg(test)]`、`#[test]`、`mod tests` 或测试辅助代码？
- [ ] 新增测试是否全部位于 `tests/`，共享 fixture 是否集中在 `tests/common/`？
- [ ] 是否为了测试而修改了 `src` 中函数的可见性？（应优先通过公开 API 或调整分层解决）
- [ ] `src/ffi/*` 是否出现 SQL、批量循环、向量编解码、分片、嵌入、缓存、文件操作？
- [ ] FFI 入口是否超过约 30 行？单个 action 是否可以继续拆分？
- [ ] 复杂逻辑是否能在 `utils` 或 `store` 层单独测试？
- [ ] FFI 层是否存在 `unwrap()` / `expect()` / `panic!()`？
- [ ] 新增的公共函数是否放到了正确的层，并在 `mod.rs` 中通过 `pub use` 暴露？
- [ ] 是否修改了 FFI 导出符号、`action`、请求/响应字段、错误码或输出上限？（默认不允许，需用户明确要求）
- [ ] 是否修改了 `docs/db.md` 或 `kv_collection` / `kv_shard` / `kv_record` 的结构、索引、分片布局、key 约定？（默认不允许，需用户明确要求）
- [ ] 是否在 `src` 下新增了子目录？（默认不允许，只能使用 `ffi/`、`utils/`、`store/`）

## 重构建议

1. 保持 `src/ffi/mod.rs` 仅包含模块声明，公共处理放在 `src/ffi/handler.rs`；
2. 保持 `src/store/mod.rs` 仅包含声明与 re-export，`Store` 定义在 `src/store/store.rs`；
3. 把 `src/utils/hex.rs`、`src/utils/search.rs`、`src/store/record.rs` 中的测试模块迁到 `tests/`，逐个文件迁移并保持 `cargo test` 通过；
4. 每次迁移只移动代码、不改变行为，并用现有 `cargo test` 验证；
5. 迁移完成后再在不改变 FFI 契约的前提下拆分具体 action，避免一次性大改。

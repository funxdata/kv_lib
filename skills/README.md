# Skills

本目录存放 kv_lib 项目的可复用技能与规范。每个技能一个子目录，入口文件为 `SKILL.md`，使用 YAML frontmatter 声明 `name` 与 `description`。

## 可用技能

| 技能 | 说明 |
| --- | --- |
| [code-style](code-style/SKILL.md) | Rust 代码规范：`src` 下的 `mod.rs` 不写代码；FFI 入口保持简单，复杂逻辑下沉到 `utils` / `store`；`src` 不写测试，所有测试统一放 `tests/`；默认不修改现有 FFI 契约和 `docs/db.md` 数据结构；不在 `src` 下新增子目录 |

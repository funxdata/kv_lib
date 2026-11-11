# 019 schema 迁移没有版本号，只支持补 `rank` 列

- **优先级**：P2
- **类型**：可维护性 / 迁移
- **位置**：`src/store/schema.rs:6-90`

## 现状

`create_schema` 使用 `CREATE TABLE IF NOT EXISTS` 建表，`migrate_schema` 只做一件事：

```rust
let columns = store.query(&path, "PRAGMA table_info(kv_record)")?;
let has_rank = columns.iter().any(...);
if !has_rank {
    store.execute(&path, "ALTER TABLE kv_record ADD COLUMN rank INTEGER NOT NULL DEFAULT 0")?;
}
```

问题：

- 没有 `schema_version` 或迁移记录表，无法知道数据库处于哪个版本；
- 后续增加列、索引、约束或修改语义时，只能继续叠加 `PRAGMA table_info` 分支；
- `ALTER TABLE ADD COLUMN` 没有并发保护，两个进程同时启动时可能一个失败；
- 迁移只针对 `kv_shard` 中登记过的分片，未登记/损坏分片不会处理；
- `create_schema` 的 `INSERT OR IGNORE` 会在新进程启动时重新插入被删除的预置集合，这一行为没有在文档中说明。

## 影响

- 升级路径不明确，旧库兼容性依赖隐式检查；
- 新字段/索引变更容易遗漏分片；
- 多实例启动时迁移可能报错。

## 建议

1. 在元数据库增加 `kv_meta(key TEXT PRIMARY KEY, value TEXT)`，写入 `schema_version`；
2. 用顺序迁移函数列表（`migrations: &[fn(&Store) -> Result<()>]`）按版本执行，每个迁移可幂等；
3. 分片迁移遍历所有登记分片，并对失败分片标记 `state=2` 而不是整体失败；
4. 为迁移增加测试：空库、旧 schema、已迁移库、重复执行；
5. 文档中说明预置集合的恢复行为。

## 验收标准

- 新库初始化后 `schema_version` 为当前版本；
- 从旧库升级只执行缺失的迁移，重复启动不重复执行；
- 迁移失败有明确错误和分片状态；
- 迁移测试覆盖空库与旧库。

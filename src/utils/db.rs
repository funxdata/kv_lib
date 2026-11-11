use anyhow::{Context, Result as AnyResult};
use rusqlite::Connection;
use rusqlite::types::ValueRef;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

pub const DEFAULT_DB_DIR: &str = "./database";

/// Storage backend. Production and tests both use SQLite; the trait keeps the
/// store layer testable with an in-memory adapter.
pub trait Db: Send + Sync {
    fn query(&self, name: &str, sql: &str) -> AnyResult<Vec<Value>>;
    fn execute(&self, name: &str, sql: &str) -> AnyResult<()>;
}

/// SQLite-backed store. Each database name (`kv`, `kv_plugin_0`, ...) maps to
/// one file under `base_dir`, so it matches the existing `./database/<name>.db`
/// layout.
pub struct SqliteDb {
    base_dir: PathBuf,
    connections: Mutex<HashMap<String, Connection>>,
}

impl SqliteDb {
    pub fn new(base_dir: impl Into<PathBuf>) -> Self {
        Self {
            base_dir: base_dir.into(),
            connections: Mutex::new(HashMap::new()),
        }
    }

    pub fn from_env() -> Self {
        let dir = std::env::var("KV_DB_DIR")
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_DB_DIR.to_string());
        Self::new(dir)
    }

    fn with_connection<T>(
        &self,
        name: &str,
        f: impl FnOnce(&Connection) -> AnyResult<T>,
    ) -> AnyResult<T> {
        let mut connections = self
            .connections
            .lock()
            .map_err(|_| anyhow::anyhow!("database connection lock poisoned"))?;
        if !connections.contains_key(name) {
            std::fs::create_dir_all(&self.base_dir).with_context(|| {
                format!(
                    "failed to create database directory {}",
                    self.base_dir.display()
                )
            })?;
            let path = self.base_dir.join(format!("{name}.db"));
            let connection = Connection::open(&path)
                .with_context(|| format!("failed to open database {}", path.display()))?;
            let _ = connection.busy_timeout(Duration::from_secs(5));
            connections.insert(name.to_string(), connection);
        }
        let connection = connections
            .get(name)
            .context("database connection was not initialized")?;
        f(connection)
    }
}

impl Db for SqliteDb {
    fn query(&self, name: &str, sql: &str) -> AnyResult<Vec<Value>> {
        self.with_connection(name, |connection| {
            let mut statement = connection.prepare(sql)?;
            let columns: Vec<String> = (0..statement.column_count())
                .map(|index| statement.column_name(index).unwrap_or("col").to_string())
                .collect();
            let mut rows = statement.query([])?;
            let mut result = Vec::new();
            while let Some(row) = rows.next()? {
                let mut object = serde_json::Map::new();
                for (index, column) in columns.iter().enumerate() {
                    let value = match row.get_ref(index)? {
                        ValueRef::Null => Value::Null,
                        ValueRef::Integer(value) => json!(value),
                        ValueRef::Real(value) => json!(value),
                        ValueRef::Text(value) => json!(String::from_utf8_lossy(value)),
                        ValueRef::Blob(value) => json!(value.to_vec()),
                    };
                    object.insert(column.clone(), value);
                }
                result.push(Value::Object(object));
            }
            Ok(result)
        })
    }

    fn execute(&self, name: &str, sql: &str) -> AnyResult<()> {
        self.with_connection(name, |connection| {
            connection.execute(sql, [])?;
            Ok(())
        })
    }
}

/// SQL string literal with single quotes doubled.
pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

pub fn in_list(values: &[String]) -> String {
    if values.is_empty() {
        return "NULL".to_string();
    }
    values
        .iter()
        .map(|value| quote(value))
        .collect::<Vec<_>>()
        .join(",")
}

pub fn as_i64(value: &Value, key: &str) -> i64 {
    match value.get(key) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

pub fn as_string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub fn as_optional_string(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(ToString::to_string)
}

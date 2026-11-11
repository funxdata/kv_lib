use super::schema;
use crate::utils::db::Db;
use crate::utils::embedding::Embedder;
use crate::utils::error::{KvError, Result};
use crate::utils::search::IndexCache;
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// Store is backend-agnostic: FFI uses `SqliteDb`, tests use an in-memory SQLite
/// adapter. All public methods call `ensure_schema` first.
pub struct Store {
    db: Arc<dyn Db>,
    embedder: Arc<dyn Embedder>,
    index: IndexCache,
    schema_ready: Mutex<bool>,
}

impl Store {
    pub fn new(db: Arc<dyn Db>, embedder: Arc<dyn Embedder>) -> Self {
        Self {
            db,
            embedder,
            index: IndexCache::default(),
            schema_ready: Mutex::new(false),
        }
    }

    pub fn embedder(&self) -> &dyn Embedder {
        self.embedder.as_ref()
    }

    pub fn index(&self) -> &IndexCache {
        &self.index
    }

    pub fn ensure_schema(&self) -> Result<()> {
        {
            let ready = self
                .schema_ready
                .lock()
                .map_err(|_| KvError::database("schema lock poisoned"))?;
            if *ready {
                return Ok(());
            }
        }

        schema::create_schema(self)?;
        schema::migrate_schema(self)?;

        {
            let mut ready = self
                .schema_ready
                .lock()
                .map_err(|_| KvError::database("schema lock poisoned"))?;
            *ready = true;
        }
        Ok(())
    }

    pub(crate) fn query(&self, name: &str, sql: &str) -> Result<Vec<Value>> {
        self.db
            .query(name, sql)
            .map_err(|err| KvError::database(format!("{err:#}")))
    }

    pub(crate) fn execute(&self, name: &str, sql: &str) -> Result<()> {
        self.db
            .execute(name, sql)
            .map_err(|err| KvError::database(format!("{err:#}")))
    }

    /// Direct database access for tests and maintenance helpers.
    pub fn db(&self) -> &dyn Db {
        self.db.as_ref()
    }
}

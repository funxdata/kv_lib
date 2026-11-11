use crate::store::Store;
use crate::utils::cjson::{DEFAULT_OUT_BUF_SIZE, write_error_limit, write_success_limit};
use crate::utils::db::SqliteDb;
use crate::utils::embedding::default_embedder;
use crate::utils::error::{KvError, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::ffi::{CStr, c_char, c_int};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, OnceLock};

fn store() -> &'static Store {
    static STORE: OnceLock<Store> = OnceLock::new();
    STORE.get_or_init(|| Store::new(Arc::new(SqliteDb::from_env()), default_embedder()))
}

fn read_body(json_in: *const c_char) -> std::result::Result<String, i32> {
    if json_in.is_null() {
        return Err(400100);
    }
    let body = unsafe { CStr::from_ptr(json_in) }
        .to_str()
        .map_err(|_| 400101)?;
    if body.trim().is_empty() {
        Ok("{}".to_string())
    } else {
        Ok(body.to_string())
    }
}

pub(crate) fn parse(body: &str) -> Result<Value> {
    serde_json::from_str(body).map_err(|err| KvError::new(400102, format!("invalid json: {err}")))
}

/// 把请求 JSON 转成具体结构，失败统一返回 `400102`。
pub(crate) fn from_value<T: DeserializeOwned>(value: Value) -> Result<T> {
    serde_json::from_value(value)
        .map_err(|err| KvError::new(400102, format!("invalid json: {err}")))
}

pub(crate) fn handle<F>(json_in: *const c_char, json_out: *mut c_char, f: F) -> c_int
where
    F: FnOnce(&Store, &str) -> Result<Value>,
{
    handle_with_limit(json_in, json_out, DEFAULT_OUT_BUF_SIZE, f)
}

pub(crate) fn handle_with_limit<F>(
    json_in: *const c_char,
    json_out: *mut c_char,
    limit: usize,
    f: F,
) -> c_int
where
    F: FnOnce(&Store, &str) -> Result<Value>,
{
    let body = match read_body(json_in) {
        Ok(body) => body,
        Err(code) => {
            let msg = if code == 400100 {
                "json_in is null"
            } else {
                "invalid utf-8"
            };
            return write_error_limit(json_out, code, msg, limit);
        }
    };
    match catch_unwind(AssertUnwindSafe(|| f(store(), &body))) {
        Ok(Ok(data)) => write_success_limit(json_out, data, limit),
        Ok(Err(err)) => write_error_limit(json_out, err.code, &err.msg, limit),
        Err(_) => write_error_limit(json_out, 500601, "internal error", limit),
    }
}

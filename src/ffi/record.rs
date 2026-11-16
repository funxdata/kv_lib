//! 记录读写：供宿主库维护键值记录（key / value / text / meta / rank）。

use super::handler::{from_value, handle, parse};
use crate::store::{
    delete_records, get_records, list_records, put_records, PutItem,
};
use crate::utils::error::{KvError, Result};
use serde::Deserialize;
use serde_json::Value;
use std::ffi::c_char;
use std::os::raw::c_int;

#[derive(Debug, Deserialize)]
struct PutReq {
    collection: String,
    items: Vec<RecordItem>,
}

#[derive(Debug, Deserialize)]
struct RecordItem {
    key: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    value_type: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    text_hash: Option<String>,
    #[serde(default)]
    meta: Option<Value>,
    #[serde(default)]
    rank: Option<i64>,
    #[serde(default)]
    force: bool,
    #[serde(default)]
    if_version: Option<i64>,
}

fn collection_arg(request: &Value) -> Result<String> {
    request
        .get("collection")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .ok_or_else(|| KvError::bad_request("collection is required"))
}

fn keys_arg(request: &Value) -> Result<Vec<String>> {
    let keys = request
        .get("keys")
        .and_then(Value::as_array)
        .ok_or_else(|| KvError::bad_request("keys is required"))?;
    keys.iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| KvError::bad_request("keys must be strings"))
        })
        .collect()
}

/// 记录操作。
///
/// 入参 `action`：`put` / `list`（默认）/ `delete` / `get`。
#[unsafe(no_mangle)]
pub extern "C" fn kv_record(json_in: *const c_char, json_out: *mut c_char) -> c_int {
    handle(json_in, json_out, |store, body| {
        let request: Value = parse(body)?;
        let action = request
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("list")
            .to_string();

        match action.as_str() {
            "put" => {
                let req: PutReq = from_value(request)?;
                let items: Vec<PutItem> = req
                    .items
                    .into_iter()
                    .map(|item| PutItem {
                        key: item.key,
                        value: item.value,
                        value_type: item.value_type,
                        text: item.text,
                        text_hash: item.text_hash,
                        meta: item.meta,
                        rank: item.rank,
                        vector: None,
                        force: item.force,
                        if_version: item.if_version,
                    })
                    .collect();
                let result = put_records(store, &req.collection, &items)?;
                Ok(serde_json::to_value(result).unwrap_or(Value::Null))
            }
            "list" => {
                let collection = collection_arg(&request)?;
                let prefix = request
                    .get("prefix")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let page = request
                    .get("page")
                    .and_then(Value::as_u64)
                    .unwrap_or(1) as usize;
                let page_size = request
                    .get("page_size")
                    .and_then(Value::as_u64)
                    .unwrap_or(20) as usize;
                let with_value = request
                    .get("with_value")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let result = list_records(
                    store,
                    &collection,
                    prefix,
                    page,
                    page_size,
                    with_value,
                )?;
                Ok(serde_json::to_value(result).unwrap_or(Value::Null))
            }
            "delete" => {
                let collection = collection_arg(&request)?;
                let keys = keys_arg(&request)?;
                let result = delete_records(store, &collection, &keys, false)?;
                Ok(serde_json::to_value(result).unwrap_or(Value::Null))
            }
            "get" => {
                let collection = collection_arg(&request)?;
                let keys = keys_arg(&request)?;
                let with_vector = request
                    .get("with_vector")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let result = get_records(store, &collection, &keys, with_vector)?;
                Ok(serde_json::to_value(result).unwrap_or(Value::Null))
            }
            other => Err(KvError::bad_request(format!("unknown action: {other}"))),
        }
    })
}

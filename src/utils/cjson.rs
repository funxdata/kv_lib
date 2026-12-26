use serde_json::{Value, json};
use std::ffi::{c_char, c_int};

/// Default output limit for `kv_collection` / `kv_embed` (1 MiB).
pub const DEFAULT_OUT_BUF_SIZE: usize = 1024 * 1024;
/// Output limit for `kv_search` (1 MiB).
pub const SEARCH_OUT_BUF_SIZE: usize = 1024 * 1024;

/// Copy a JSON response into the caller-provided buffer with an explicit limit.
pub fn write_json_out_limit(json_out: *mut c_char, value: Value, limit: usize) -> c_int {
    let text = value.to_string();
    let bytes = text.as_bytes();
    unsafe {
        if json_out.is_null() {
            return -1;
        }
        if bytes.len() >= limit {
            return -2;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), json_out as *mut u8, bytes.len());
        *json_out.add(bytes.len()) = 0;
    }
    0
}

pub fn write_error_limit(json_out: *mut c_char, code: i32, msg: &str, limit: usize) -> c_int {
    write_json_out_limit(
        json_out,
        json!({ "code": code, "data": {}, "msg": msg }),
        limit,
    )
}

pub fn write_success_limit(json_out: *mut c_char, data: Value, limit: usize) -> c_int {
    write_json_out_limit(
        json_out,
        json!({ "code": 200, "data": data, "msg": "success" }),
        limit,
    )
}

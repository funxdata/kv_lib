//! kv_lib — generic key-value store with vector search.
//!
//! The public surface is the `kv_*` C ABI; implementation modules live under
//! `utils` and remain usable from Rust tests.

pub mod ffi;
pub mod store;
pub mod utils;

pub use store::Store;
pub use utils::db;
pub use utils::embedding;
pub use utils::error;
pub use utils::error::{KvError, Result};
pub use utils::search;

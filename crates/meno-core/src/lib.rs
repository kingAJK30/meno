//! UI-free core of Meno: deck format, storage, scheduling, grading, LLM.

pub mod format;
pub mod model;
pub mod store;

/// Crate version, exposed for the front-end's `--version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

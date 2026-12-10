//! UI-free core of Meno: deck format, storage, scheduling, grading, LLM.

pub mod format;
pub mod grade;
pub mod model;
pub mod schedule;
pub mod store;
pub mod study;

/// Crate version, exposed for the front-end's `--version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

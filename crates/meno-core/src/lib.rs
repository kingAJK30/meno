//! UI-free core of Meno: deck format, storage, scheduling, grading, LLM.

pub mod anki;
pub mod config;
pub mod endless;
pub mod format;
pub mod generate;
pub mod grade;
pub mod input;
pub mod llm;
pub mod model;
pub mod schedule;
pub mod session;
pub mod settings;
pub mod stats;
pub mod store;
pub mod study;
pub mod tex;

/// Crate version, exposed for the front-end's `--version`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

//! Runs a command unchanged and records its output, outcome and timing in SQLite.
//!
//! The binary is a thin wrapper around this library, so that tests can read stores and play a
//! terminal user without `unsafe` code of their own.

pub mod environment;
pub mod git;
pub mod invocation;
pub mod limits;
pub mod outcome;
pub mod platform;
pub mod queue;
pub mod recorder;
pub mod report;
pub mod run;
pub mod settings;
pub mod store;
pub mod stream;

/// Name of the tool in messages, in its settings and in the path of the default store.
pub const NAME: &str = "logrun";

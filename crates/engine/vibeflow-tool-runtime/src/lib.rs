//! Custom tools written in Rust.
//!
//! The source of a tool is compiled to WebAssembly with the SDK of `sdk/lib.rs`, then run by an
//! interpreter which gives it the network, the logs and the clock, and nothing else: no file, no
//! process, no environment. Memory and duration are limited, and a run can be cancelled.

mod compile;
mod run;

pub use compile::{CompileError, compile, is_rust, source_key};
pub use run::{RunError, ToolOutput, run};

/// The SDK given to the tools, also shown as documentation.
pub const SDK: &str = include_str!("../sdk/lib.rs");

#[cfg(test)]
mod tests;

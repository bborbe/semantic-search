//! Semantic search over markdown files.
//!
//! What it does in detail is written down in `docs/design/behaviour.md`.

pub mod cli;
pub mod embed;
pub mod files;
pub mod http;
pub mod index;
pub mod logging;
pub mod mcp;
pub mod patterns;
pub mod pyyaml;
pub mod scopes;
pub mod service;
pub mod text;
pub mod vectors;
pub mod watch;

pub const VERSION: &str = env!("SEMANTIC_SEARCH_VERSION");

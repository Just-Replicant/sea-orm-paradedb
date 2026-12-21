//! ParadeDB (`pg_search` 0.28.3+) SQL AST, tokenizers, and index DDL builders for SeaQuery 1.0.
//!
//! This crate has zero async runtime or `sqlx` dependency and can be used standalone
//! with `sea-query` or through `sea-orm-paradedb`.

#![warn(missing_docs)]

pub mod error;
pub mod indexing;
pub mod synonym;
pub mod tokenizer;

pub use error::ValidationError;
pub use indexing::{MAX_INDEX_COLUMNS, VECTOR_ALLOW_SCALAR_PARTITION_SQL};

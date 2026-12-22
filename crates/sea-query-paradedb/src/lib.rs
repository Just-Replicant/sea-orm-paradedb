//! ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) SQL AST, tokenizers, and index DDL builders for SeaQuery 1.0.
//!
//! This crate has zero async runtime or `sqlx` dependency and can be used standalone
//! with `sea-query` or through `sea-orm-paradedb`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod error;
pub mod indexing;
pub mod synonym;
pub mod tokenizer;
pub mod version;

pub use error::ValidationError;
pub use indexing::{
    MAX_INDEX_COLUMNS, MAX_VECTOR_DIMENSIONS, VECTOR_ALLOW_SCALAR_PARTITION_SQL,
    VECTOR_RESET_SCALAR_PARTITION_SQL,
};
pub use version::{
    MIN_PG_SEARCH_VERSION, TARGET_PG_SEARCH_VERSION, ensure_pg_search_version,
    pg_search_version_meets_floor,
};

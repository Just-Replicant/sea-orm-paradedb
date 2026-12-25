//! ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) SQL AST, tokenizers, and index DDL builders for SeaQuery 1.0.
//!
//! This crate has zero async runtime or `sqlx` dependency and can be used standalone
//! with `sea-query` or through `sea-orm-paradedb`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod diagnostics;
pub mod error;
pub mod expr;
pub mod indexing;
pub mod proximity;
pub mod query;
pub mod range;
pub mod scoring;
pub mod search;
pub mod synonym;
pub mod tokenizer;
pub mod version;

pub use diagnostics::{
    DiagnosticQuery, ExplainFormat, ExplainOptions, VerifyAllIndexesOptions, VerifyIndexOptions,
};
pub use error::ValidationError;
pub use expr::{
    FuzzyOptions, IntoPdbRhs, IntoPdbTermSet, MAX_BOOST_FACTOR, MIN_BOOST_FACTOR, ParadeDbExpr,
};
pub use indexing::{
    MAX_INDEX_COLUMNS, MAX_VECTOR_DIMENSIONS, VECTOR_ALLOW_SCALAR_PARTITION_SQL,
    VECTOR_RESET_SCALAR_PARTITION_SQL,
};
pub use proximity::ProximityExpr;
pub use query::PdbQuery;
pub use range::{BoundRange, PgRangeType, RangeLimit};
pub use scoring::{
    SnippetOptions, SnippetPositionsOptions, SnippetSortBy, SnippetsOptions,
    decode_snippet_positions,
};
pub use search::{
    FuzzyTermOptions, MAX_PARSE_QUERY_LEN, MAX_REGEX_PATTERN_LEN, MatchOptions,
    MoreLikeThisOptions, ParseOptions, RangeTermRelation, RegexPhraseOptions,
};
pub use version::{
    MIN_PG_SEARCH_VERSION, TARGET_PG_SEARCH_VERSION, ensure_pg_search_version,
    pg_search_version_meets_floor,
};

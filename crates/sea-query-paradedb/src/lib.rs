//! ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) SQL AST, tokenizers, and index DDL builders for SeaQuery 1.0.
//!
//! This crate has zero async runtime or `sqlx` dependency and can be used standalone
//! with `sea-query` or through `sea-orm-paradedb`.
//!
//! # Quick example
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::scoring::{self, SnippetOptions};
//!
//! let snippet = scoring::snippet("description", SnippetOptions::default().max_num_chars(120)).unwrap();
//! let (sql, values) = Query::select()
//!     .column(Alias::new("id"))
//!     .expr_as(scoring::score("id"), Alias::new("score"))
//!     .expr_as(snippet, Alias::new("snippet"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
//!     .order_by_expr(scoring::score("id"), sea_query::Order::Desc)
//!     .limit(10)
//!     .build(PostgresQueryBuilder);
//!
//! assert!(sql.contains("pdb.score"));
//! assert!(sql.contains("pdb.snippet"));
//! assert!(sql.contains("|||"));
//! assert!(!values.0.is_empty());
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod agg;
pub mod diagnostics;
pub mod error;
pub mod expr;
pub mod hybrid;
pub mod indexing;
pub mod join;
pub mod proximity;
pub mod query;
pub mod range;
pub mod scoring;
pub mod search;
pub mod synonym;
pub mod tokenizer;
pub mod vector;
pub mod version;

pub use agg::{
    Agg, AggExpr, AggOrder, AggregateVisibility, CardinalityAgg, CombineAggExpr, DateHistogramAgg,
    FN_AGG, FN_COMBINE_AGG, HistogramAgg, PercentilesAgg, RangeAgg, TermsAgg, TopHitsAgg,
};
pub use diagnostics::{
    DiagnosticQuery, ExplainFormat, ExplainOptions, VerifyAllIndexesOptions, VerifyIndexOptions,
};
pub use error::ValidationError;
pub use expr::{
    FuzzyOptions, IntoPdbRhs, IntoPdbTermSet, MAX_BOOST_FACTOR, MIN_BOOST_FACTOR, ParadeDbExpr,
};
pub use hybrid::{DEFAULT_RRF_K, RrfBranch, RrfBranchKind, RrfBuilder};
pub use indexing::{
    MAX_INDEX_COLUMNS, MAX_VECTOR_DIMENSIONS, VECTOR_ALLOW_SCALAR_PARTITION_SQL,
    VECTOR_RESET_SCALAR_PARTITION_SQL,
};
pub use join::{JoinPushdown, JoinScoreOrder, JoinType, JoinVectorOrder};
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
pub use vector::{
    IntoPdbVector, MAX_FIELD_TOP_K_KEYS, MAX_VECTOR_TIEBREAKERS, OP_COSINE_DISTANCE,
    OP_INNER_PRODUCT, OP_L2_DISTANCE, UnfilteredAnnShape, VectorRhs,
};
pub use version::{
    MIN_PG_SEARCH_VERSION, TARGET_PG_SEARCH_VERSION, ensure_pg_search_version,
    pg_search_version_meets_floor,
};

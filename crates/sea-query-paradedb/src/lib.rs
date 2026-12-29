//! ParadeDB (`pg_search` 0.28.4+) SQL AST, tokenizers, and index DDL builders for SeaQuery 1.0.
//!
//! This crate has zero async runtime or `sqlx` dependency and can be used standalone
//! with `sea-query` or through `sea-orm-paradedb` / `sea-orm-1-paradedb`.
//!
//! # Quick example
//!
//! ```
//! # #[cfg(feature = "sea-query-1")] {
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::scoring::{self, ScoreVisibility, SnippetOptions};
//!
//! let snippet = scoring::snippet("description", SnippetOptions::default().max_num_chars(120)).unwrap();
//! let score = scoring::score_with_visibility("id", ScoreVisibility::PrivateIndex).unwrap();
//! let (sql, values) = Query::select()
//!     .column(Alias::new("id"))
//!     .expr_as(score.clone(), Alias::new("score"))
//!     .expr_as(snippet, Alias::new("snippet"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
//!     .order_by_expr(score, sea_query::Order::Desc)
//!     .limit(10)
//!     .build(PostgresQueryBuilder);
//!
//! assert!(sql.contains("pdb.score"));
//! assert!(sql.contains("pdb.snippet"));
//! assert!(sql.contains("|||"));
//! assert!(!values.0.is_empty());
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// Pure-SQL / validation modules available under both SeaQuery 1.0 and `sea-query-0-32`.
pub mod citus;
pub mod error;
pub mod guc;
pub mod json;
pub mod migrate_v1;
pub mod replication;
pub mod tokenizer;
pub mod version;

// SeaQuery 1.0 AST modules.
#[cfg(feature = "sea-query-1")]
pub mod agg;
#[cfg(feature = "sea-query-1")]
pub mod chunk;
#[cfg(feature = "sea-query-1")]
pub mod diagnostics;
#[cfg(feature = "sea-query-1")]
pub mod expr;
#[cfg(feature = "sea-query-1")]
pub mod hybrid;
#[cfg(feature = "sea-query-1")]
pub mod indexing;
#[cfg(feature = "sea-query-1")]
pub mod join;
#[cfg(feature = "sea-query-1")]
pub mod page;
#[cfg(feature = "sea-query-1")]
pub mod proximity;
#[cfg(feature = "sea-query-1")]
pub mod query;
#[cfg(feature = "sea-query-1")]
pub mod range;
#[cfg(feature = "sea-query-1")]
pub mod scoring;
#[cfg(feature = "sea-query-1")]
pub mod search;
#[cfg(feature = "sea-query-1")]
pub mod synonym;
#[cfg(feature = "sea-query-1")]
pub mod vector;

pub use citus::CITUS_SHARED_PRELOAD_LIBRARIES;
pub use error::ValidationError;
pub use guc::{GucValue, ParadeDbGuc, PlannerWarningsLevel};
pub use json::{
    JsonDynamicMatch, JsonDynamicRule, JsonDynamicRules, JsonDynamicType, PDB_TYPE_JSON_DYNAMIC,
    escape_json_key_dots, json_literal_dot_query,
};
pub use migrate_v1::{V1RewriteResult, rewrite_v1_sql};
pub use replication::{SCHEMA_CHANGE_CHECKLIST, SubscriptionOptions};
pub use version::{
    MIN_PG_SEARCH_VERSION, PgSearchCapabilities, TARGET_PG_SEARCH_VERSION,
    ensure_pg_search_version, parse_pg_search_version, pg_search_capabilities,
    pg_search_version_meets_floor, version_at_least,
};

#[cfg(feature = "sea-query-1")]
pub use agg::{
    Agg, AggExpr, AggOrder, AggregateVisibility, CardinalityAgg, CardinalityFacet, CombineAggExpr,
    DateHistogramAgg, DateHistogramBucket, DateHistogramFacet, FN_AGG, FN_COMBINE_AGG, FacetResult,
    FilterBucket, FiltersAgg, FiltersFacet, HistogramAgg, HistogramBucket, HistogramFacet,
    MetricValue, PercentilesAgg, PercentilesFacet, RangeAgg, RangeFacet, RangeFacetBucket,
    StatsFacet, TermsAgg, TermsBucket, TermsFacet, TopHit, TopHitsAgg, TopHitsFacet,
};
#[cfg(feature = "sea-query-1")]
pub use chunk::{ChunkSearchBuilder, nearest_documents};
#[cfg(feature = "sea-query-1")]
pub use diagnostics::{
    DiagnosticQuery, ExplainFormat, ExplainOptions, VerifyAllIndexesOptions, VerifyIndexOptions,
};
#[cfg(feature = "sea-query-1")]
pub use expr::{
    FuzzyOptions, IntoPdbRhs, IntoPdbTermSet, MAX_BOOST_FACTOR, MIN_BOOST_FACTOR, ParadeDbExpr,
};
#[cfg(feature = "sea-query-1")]
pub use hybrid::{
    DEFAULT_RRF_K, LinearFusionBuilder, Normalization, RrfBranch, RrfBranchKind, RrfBuilder,
};
#[cfg(feature = "sea-query-1")]
pub use indexing::{
    MAX_INDEX_COLUMNS, MAX_VECTOR_DIMENSIONS, MaterializedViewIndexHelper, PartialIndexPredicate,
    VECTOR_ALLOW_SCALAR_PARTITION_SQL, VECTOR_RESET_SCALAR_PARTITION_SQL,
};
#[cfg(feature = "sea-query-1")]
pub use join::{
    JoinPushdown, JoinScoreOrder, JoinType, JoinVectorOrder, PartitionedJoinSpec,
    TopKThenJoinBuilder,
};
#[cfg(feature = "sea-query-1")]
pub use page::{
    DEFAULT_MAX_TOP_K_OFFSET, SearchAfter, SearchAfterKey, SortDirection, validate_offset,
};
#[cfg(feature = "sea-query-1")]
pub use proximity::ProximityExpr;
#[cfg(feature = "sea-query-1")]
pub use query::PdbQuery;
#[cfg(feature = "sea-query-1")]
pub use range::{BoundRange, PgRangeType, RangeLimit};
#[cfg(feature = "sea-query-1")]
pub use scoring::{
    ScoreVisibility, SnippetOptions, SnippetPositionsOptions, SnippetSortBy, SnippetsOptions,
    decode_snippet_positions,
};
#[cfg(feature = "sea-query-1")]
pub use search::{
    AutocompleteOptions, BooleanQuery, FuzzyTermOptions, MAX_PARSE_QUERY_LEN,
    MAX_REGEX_PATTERN_LEN, MatchOptions, MoreLikeThisOptions, MultiMatchOperator,
    MultiMatchOptions, ParseOptions, RangeTermRelation, RegexPhraseOptions,
};
#[cfg(feature = "sea-query-1")]
pub use vector::{
    IntoPdbVector, MAX_FIELD_TOP_K_KEYS, MAX_VECTOR_TIEBREAKERS, OP_COSINE_DISTANCE,
    OP_INNER_PRODUCT, OP_L2_DISTANCE, PdbBitVec, PdbHalfVec, PdbSparseVec, UnfilteredAnnShape,
    VectorExplainMetrics, VectorRhs, scalar_subquery_rhs,
};

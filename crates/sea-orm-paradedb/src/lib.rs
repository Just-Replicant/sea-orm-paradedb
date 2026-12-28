//! ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) integration for SeaORM 2.0 and SeaQuery 1.0.
//!
//! Re-exports the pure SQL/DDL layer from [`sea_query_paradedb`] alongside
//! SeaORM column/entity lexical search extensions and migration helpers under the `migration` feature.
//!
//! ```
//! use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
//! use sea_orm_paradedb::tokenizer::{SimpleOptions, Tokenizer};
//!
//! let sql = ParadeDbIndex::create("search_idx")
//!     .on("items")
//!     .key("id")
//!     .field(
//!         ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
//!             SimpleOptions::default().stemmer("english"),
//!         )),
//!     )
//!     .build_sql()
//!     .unwrap();
//! assert!(sql.contains("USING paradedb"));
//! ```
//!
//! # Scoring and highlighting
//!
//! ```
//! use sea_orm_paradedb::expr::ParadeDbExpr;
//! use sea_orm_paradedb::search::{self, SnippetOptions};
//! use sea_query::{Alias, Expr, Order, PostgresQueryBuilder, Query};
//!
//! let snippet = search::snippet("description", SnippetOptions::default().max_num_chars(120)).unwrap();
//! let (sql, _) = Query::select()
//!     .column(Alias::new("id"))
//!     .expr_as(search::score("id"), Alias::new("score"))
//!     .expr_as(snippet, Alias::new("snippet"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
//!     .order_by_expr(search::score("id"), Order::Desc)
//!     .limit(10)
//!     .build(PostgresQueryBuilder);
//! assert!(sql.contains("pdb.score"));
//! assert!(sql.contains("pdb.snippet"));
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod column_ext;
pub mod diagnostics;
pub mod error;
pub mod hybrid;
#[cfg(feature = "migration")]
pub mod migration;
pub mod search_result;
pub mod select_ext;

#[cfg(feature = "macros")]
pub use sea_orm_paradedb_macros as macros;
#[cfg(feature = "macros")]
pub use sea_orm_paradedb_macros::ParadeDbSearchResult;

pub use sea_query_paradedb::{
    DEFAULT_RRF_K, FN_AGG, FN_COMBINE_AGG, MAX_BOOST_FACTOR, MAX_FIELD_TOP_K_KEYS,
    MAX_INDEX_COLUMNS, MAX_PARSE_QUERY_LEN, MAX_REGEX_PATTERN_LEN, MAX_VECTOR_DIMENSIONS,
    MAX_VECTOR_TIEBREAKERS, MIN_BOOST_FACTOR, MIN_PG_SEARCH_VERSION, OP_COSINE_DISTANCE,
    OP_INNER_PRODUCT, OP_L2_DISTANCE, TARGET_PG_SEARCH_VERSION, VECTOR_ALLOW_SCALAR_PARTITION_SQL,
    VECTOR_RESET_SCALAR_PARTITION_SQL, agg, ensure_pg_search_version, expr, indexing, join,
    pg_search_version_meets_floor, proximity, query, range, scoring, search, synonym, tokenizer,
    vector, version,
};

pub use column_ext::{ParadeDbColumnExt, ParadeDbEntityExt};
pub use error::{ParadeDbError, ValidationError, validation_to_db_err};
pub use search_result::{ParadeDbProjection, ParadeDbSearchResult};
pub use select_ext::{ParadeDbCheckedSelect, ParadeDbSelectExt};

/// Common imports for ParadeDB lexical search, indexing, tokenizers, and migrations.
pub mod prelude {
    pub use crate::agg::{
        Agg, AggExpr, AggOrder, AggregateVisibility, CardinalityAgg, CombineAggExpr,
        DateHistogramAgg, FN_AGG, FN_COMBINE_AGG, HistogramAgg, PercentilesAgg, RangeAgg, TermsAgg,
        TopHitsAgg, agg, agg_default, combine_agg, try_agg,
    };
    pub use crate::column_ext::{ParadeDbColumnExt, ParadeDbEntityExt};
    pub use crate::diagnostics::{explain, version_info};
    pub use crate::error::{ParadeDbError, ValidationError};
    pub use crate::expr::{FuzzyOptions, IntoPdbRhs, IntoPdbTermSet, ParadeDbExpr};
    pub use crate::hybrid::{
        DEFAULT_RRF_K, RrfBranch, RrfBranchKind, RrfBuilder, execute_rrf, rrf,
    };
    pub use crate::indexing::{
        CreatePgSearchExtensionStatement, MAX_INDEX_COLUMNS, MAX_VECTOR_DIMENSIONS, ParadeDbField,
        ParadeDbIndex, ParadeDbIndexAlterStatement, ParadeDbIndexCreateStatement,
        ParadeDbIndexDropStatement, ParadeDbIndexOptions, ParadeDbReindexStatement, Quantization,
        VECTOR_ALLOW_SCALAR_PARTITION_SQL, VECTOR_RESET_SCALAR_PARTITION_SQL, VectorField,
        VectorMetric, VectorOpClass, pdb_vector_type,
    };
    pub use crate::join::{JoinPushdown, JoinScoreOrder, JoinType, JoinVectorOrder};
    #[cfg(feature = "migration")]
    pub use crate::migration::{
        ParadeDbIndexStatus, ParadeDbSchemaManagerExt, create_index_concurrently,
        drop_index_concurrently, drop_invalid_paradedb_indexes, ensure_pg_search_ready,
        paradedb_index_status, pg_search_extversion, reindex_concurrently,
    };
    pub use crate::proximity::{
        ProximityExpr, prox_array, prox_clause, prox_clause_in_order, prox_not, prox_regex,
        prox_term, proximity, proximity_clause, proximity_in_order,
    };
    pub use crate::query::PdbQuery;
    pub use crate::range::{BoundRange, PgRangeType, RangeLimit};
    pub use crate::search::{
        FuzzyTermOptions, MAX_PARSE_QUERY_LEN, MAX_REGEX_PATTERN_LEN, MatchOptions,
        MoreLikeThisOptions, ParseOptions, RangeTermRelation, RegexPhraseOptions, SnippetOptions,
        SnippetPositionsOptions, SnippetSortBy, SnippetsOptions, all, boost, const_score,
        decode_snippet_positions, empty, exists, expand_synonym, explain_score, explain_score_expr,
        fuzzy, fuzzy_term, fuzzy_with, match_conjunction, match_conjunction_array,
        match_disjunction, match_disjunction_array, match_query, more_like_this_doc,
        more_like_this_id, parse, parse_with_field, phrase, phrase_array, phrase_prefix,
        phrase_tokens, query, range, range_bound, range_expr, range_term, range_term_bound,
        range_term_expr, range_term_value, regex, regex_phrase, score, score_expr, slop, snippet,
        snippet_expr, snippet_positions, snippet_positions_expr, snippet_positions_json_expr,
        snippets, snippets_expr, table_search, term, term_set, tokenize,
    };
    pub use crate::search_result::{ParadeDbProjection, ParadeDbSearchResult};
    pub use crate::select_ext::{ParadeDbCheckedSelect, ParadeDbSelectExt};
    pub use crate::synonym::{
        SynonymIndexCreateStatement, SynonymTableCreateStatement, SynonymTableDropStatement,
        expand_subquery,
    };
    pub use crate::tokenizer::{
        ChineseCompatibleOptions, ChineseConvert, EdgeNgramOptions, FieldOptions, IcuOptions,
        JiebaOptions, LinderaLanguage, LinderaOptions, LiteralNormalizedOptions, LiteralOptions,
        NgramOptions, RecordOption, RegexPatternOptions, SimpleOptions, SourceCodeOptions,
        StandardTokenizerOptions, TokenChar, TokenFilters, Tokenizer, UnicodeWordsOptions,
        WhitespaceOptions,
    };
    pub use crate::vector::{
        IntoPdbVector, MAX_FIELD_TOP_K_KEYS, MAX_VECTOR_TIEBREAKERS, OP_COSINE_DISTANCE,
        OP_INNER_PRODUCT, OP_L2_DISTANCE, ParadeDbVector, PgVector, UnfilteredAnnShape, VectorRhs,
        expr_rhs, pgvector_rhs,
    };
    pub use crate::version::{
        MIN_PG_SEARCH_VERSION, TARGET_PG_SEARCH_VERSION, ensure_pg_search_version,
        pg_search_version_meets_floor,
    };
    #[cfg(feature = "macros")]
    pub use sea_orm_paradedb_macros::ParadeDbSearchResult;
}

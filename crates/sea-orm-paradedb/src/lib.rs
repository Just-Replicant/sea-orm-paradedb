//! ParadeDB (`pg_search` 0.28.4+) integration for SeaORM 2.0 and SeaQuery 1.0.
//!
//! Re-exports the pure SQL/DDL layer from [`sea_query_paradedb`] alongside
//! SeaORM column/entity search extensions, `PdbVector` entity mapping, typed facet
//! decoding, session GUC / recall helpers, derive macros, and migration helpers.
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

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod column_ext;
pub mod diagnostics;
pub mod entity_ext;
pub mod error;
pub mod facet;
pub mod hybrid;
#[cfg(feature = "migration")]
pub mod migration;
pub mod search_result;
pub mod select_ext;
pub mod session;
pub mod types;

#[cfg(feature = "macros")]
pub use sea_orm_paradedb_macros as macros;
#[cfg(feature = "macros")]
pub use sea_orm_paradedb_macros::{ParadeDbEntity, ParadeDbIndex, ParadeDbSearchResult};

pub use sea_query_paradedb::{
    CITUS_SHARED_PRELOAD_LIBRARIES, DEFAULT_MAX_TOP_K_OFFSET, DEFAULT_RRF_K, FN_AGG,
    FN_COMBINE_AGG, MAX_BOOST_FACTOR, MAX_FIELD_TOP_K_KEYS, MAX_INDEX_COLUMNS, MAX_PARSE_QUERY_LEN,
    MAX_REGEX_PATTERN_LEN, MAX_VECTOR_DIMENSIONS, MAX_VECTOR_TIEBREAKERS, MIN_BOOST_FACTOR,
    MIN_PG_SEARCH_VERSION, OP_COSINE_DISTANCE, OP_INNER_PRODUCT, OP_L2_DISTANCE,
    PDB_TYPE_JSON_DYNAMIC, SCHEMA_CHANGE_CHECKLIST, TARGET_PG_SEARCH_VERSION,
    VECTOR_ALLOW_SCALAR_PARTITION_SQL, VECTOR_RESET_SCALAR_PARTITION_SQL, agg, chunk, citus,
    ensure_pg_search_version, expr, guc, indexing, join, json, migrate_v1, page,
    pg_search_capabilities, pg_search_version_meets_floor, proximity, query, range, replication,
    rewrite_v1_sql, scoring, search, synonym, tokenizer, vector, version,
};

pub use column_ext::{ParadeDbColumnExt, ParadeDbEntityExt};
pub use entity_ext::ParadeDbEntityDefaults;
pub use error::{ParadeDbError, ValidationError, validation_to_db_err};
pub use facet::{
    CardinalityFacet, DateHistogramFacet, FacetResult, FiltersFacet, HistogramFacet, MetricValue,
    PercentilesFacet, RangeFacet, StatsFacet, TermsFacet, TopHitsFacet, decode_facet,
    decode_facet_result, decode_filters_facet,
};
pub use search_result::{ParadeDbProjection, ParadeDbSearchResult};
pub use select_ext::{ParadeDbCheckedSelect, ParadeDbSelectExt};
pub use types::{PdbBitVec, PdbHalfVec, PdbSparseVec, PdbVector, pdb_vector_column_type};

/// Common imports for ParadeDB lexical search, indexing, tokenizers, facets, vectors, and migrations.
pub mod prelude {
    pub use crate::agg::{
        Agg, AggExpr, AggOrder, AggregateVisibility, CardinalityAgg, CombineAggExpr,
        DateHistogramAgg, FN_AGG, FN_COMBINE_AGG, FiltersAgg, HistogramAgg, PercentilesAgg,
        RangeAgg, TermsAgg, TopHitsAgg, agg, agg_default, combine_agg, try_agg,
    };
    pub use crate::chunk::{ChunkSearchBuilder, nearest_documents};
    pub use crate::column_ext::{ParadeDbColumnExt, ParadeDbEntityExt};
    pub use crate::diagnostics::{explain, readiness_check, version_info};
    pub use crate::entity_ext::ParadeDbEntityDefaults;
    pub use crate::error::{ParadeDbError, ValidationError};
    pub use crate::expr::{FuzzyOptions, IntoPdbRhs, IntoPdbTermSet, ParadeDbExpr};
    pub use crate::facet::{
        CardinalityFacet, DateHistogramFacet, FacetResult, FiltersFacet, HistogramFacet,
        MetricValue, PercentilesFacet, RangeFacet, StatsFacet, TermsFacet, TopHitsFacet,
        decode_facet, decode_facet_result, decode_filters_facet,
    };
    pub use crate::guc::{GucValue, ParadeDbGuc, PlannerWarningsLevel};
    pub use crate::hybrid::{
        DEFAULT_RRF_K, LinearFusionBuilder, Normalization, RrfBranch, RrfBranchKind, RrfBuilder,
        execute_linear, execute_rrf, linear, rrf,
    };
    pub use crate::indexing::{
        CreatePgSearchExtensionStatement, MAX_INDEX_COLUMNS, MAX_VECTOR_DIMENSIONS,
        MaterializedViewIndexHelper, ParadeDbField, ParadeDbIndex, ParadeDbIndexAlterStatement,
        ParadeDbIndexCreateStatement, ParadeDbIndexDropStatement, ParadeDbIndexOptions,
        ParadeDbReindexStatement, PartialIndexPredicate, Quantization,
        VECTOR_ALLOW_SCALAR_PARTITION_SQL, VECTOR_RESET_SCALAR_PARTITION_SQL, VectorField,
        VectorMetric, VectorOpClass, pdb_bit_type, pdb_halfvec_type, pdb_sparsevec_type,
        pdb_vector_type,
    };
    pub use crate::join::{
        JoinPushdown, JoinScoreOrder, JoinType, JoinVectorOrder, PartitionedJoinSpec,
        TopKThenJoinBuilder,
    };
    pub use crate::json::{
        JsonDynamicMatch, JsonDynamicRule, JsonDynamicRules, JsonDynamicType, escape_json_key_dots,
        json_literal_dot_query,
    };
    #[cfg(feature = "migration")]
    pub use crate::migration::{
        IndexBuildProgress, ParadeDbIndexStatus, ParadeDbSchemaManagerExt, alter_extension_update,
        convert_pgvector_to_pdb_vector, create_index_concurrently, drop_index_concurrently,
        drop_invalid_paradedb_indexes, ensure_pg_search_ready, paradedb_index_status,
        pg_search_extversion, poll_index_build_progress, rebuild_index_zero_downtime,
        reindex_concurrently,
    };
    pub use crate::page::{
        DEFAULT_MAX_TOP_K_OFFSET, SearchAfter, SearchAfterKey, SortDirection, validate_offset,
    };
    pub use crate::proximity::{
        ProximityExpr, prox_array, prox_clause, prox_clause_in_order, prox_not, prox_regex,
        prox_term, proximity, proximity_clause, proximity_in_order,
    };
    pub use crate::query::PdbQuery;
    pub use crate::range::{BoundRange, PgRangeType, RangeLimit};
    pub use crate::search::{
        AutocompleteOptions, BooleanQuery, FuzzyTermOptions, MAX_PARSE_QUERY_LEN,
        MAX_REGEX_PATTERN_LEN, MatchOptions, MoreLikeThisOptions, MultiMatchOperator,
        MultiMatchOptions, ParseOptions, RangeTermRelation, RegexPhraseOptions, ScoreVisibility,
        SnippetOptions, SnippetPositionsOptions, SnippetSortBy, SnippetsOptions, all, autocomplete,
        boolean, boost, case_order_union_all, const_score, decode_snippet_positions, empty, exists,
        expand_synonym, explain_score, explain_score_expr, external_index_and, fuzzy, fuzzy_term,
        fuzzy_with, match_conjunction, match_conjunction_array, match_disjunction,
        match_disjunction_array, match_query, more_like_this_doc, more_like_this_id, multi_match,
        parse, parse_with_field, phrase, phrase_array, phrase_prefix, phrase_tokens, query, range,
        range_bound, range_expr, range_term, range_term_bound, range_term_expr, range_term_value,
        regex, regex_phrase, score, score_expr, score_expr_with_visibility, score_sum,
        score_weighted, score_with_visibility, slop, snippet, snippet_expr, snippet_positions,
        snippet_positions_expr, snippet_positions_json_expr, snippets, snippets_expr, table_search,
        term, term_set, tokenize, tokenize_preview,
    };
    pub use crate::search_result::{ParadeDbProjection, ParadeDbSearchResult};
    pub use crate::select_ext::{ParadeDbCheckedSelect, ParadeDbSelectExt};
    pub use crate::session::{
        measure_recall_at_k, pg_search_version_probe, probe_vector_type_capability, recall_at_k,
        reset_guc, set_guc, set_local_guc, set_local_rank_join_min_rows,
        set_planner_warnings_error, set_vector_adaptive_probing, set_vector_cluster_max_probe,
        show_guc, vector_exact_search,
    };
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
    pub use crate::types::{
        PdbBitVec, PdbHalfVec, PdbSparseVec, PdbVector, pdb_vector_column_type,
    };
    pub use crate::vector::{
        IntoPdbVector, MAX_FIELD_TOP_K_KEYS, MAX_VECTOR_TIEBREAKERS, OP_COSINE_DISTANCE,
        OP_INNER_PRODUCT, OP_L2_DISTANCE, ParadeDbVector, PgVector, UnfilteredAnnShape,
        VectorExplainMetrics, VectorRhs, expr_rhs, pgvector_rhs, scalar_subquery_rhs,
    };
    pub use crate::version::{
        MIN_PG_SEARCH_VERSION, PgSearchCapabilities, TARGET_PG_SEARCH_VERSION,
        ensure_pg_search_version, pg_search_capabilities, pg_search_version_meets_floor,
    };
    #[cfg(feature = "macros")]
    pub use sea_orm_paradedb_macros::{ParadeDbEntity, ParadeDbIndex, ParadeDbSearchResult};
}

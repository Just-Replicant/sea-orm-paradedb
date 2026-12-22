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

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod column_ext;
pub mod error;
#[cfg(feature = "migration")]
pub mod migration;

#[cfg(feature = "macros")]
pub use sea_orm_paradedb_macros as macros;

pub use sea_query_paradedb::{
    MAX_BOOST_FACTOR, MAX_INDEX_COLUMNS, MAX_PARSE_QUERY_LEN, MAX_REGEX_PATTERN_LEN,
    MAX_VECTOR_DIMENSIONS, MIN_BOOST_FACTOR, MIN_PG_SEARCH_VERSION, TARGET_PG_SEARCH_VERSION,
    VECTOR_ALLOW_SCALAR_PARTITION_SQL, VECTOR_RESET_SCALAR_PARTITION_SQL, ensure_pg_search_version,
    expr, indexing, pg_search_version_meets_floor, proximity, query, range, search, synonym,
    tokenizer, version,
};

pub use column_ext::{ParadeDbColumnExt, ParadeDbEntityExt};
pub use error::{ParadeDbError, ValidationError, validation_to_db_err};

/// Common imports for ParadeDB lexical search, indexing, tokenizers, and migrations.
pub mod prelude {
    pub use crate::column_ext::{ParadeDbColumnExt, ParadeDbEntityExt};
    pub use crate::error::{ParadeDbError, ValidationError};
    pub use crate::expr::{FuzzyOptions, IntoPdbRhs, IntoPdbTermSet, ParadeDbExpr};
    pub use crate::indexing::{
        CreatePgSearchExtensionStatement, MAX_INDEX_COLUMNS, MAX_VECTOR_DIMENSIONS, ParadeDbField,
        ParadeDbIndex, ParadeDbIndexAlterStatement, ParadeDbIndexCreateStatement,
        ParadeDbIndexDropStatement, ParadeDbIndexOptions, ParadeDbReindexStatement, Quantization,
        VECTOR_ALLOW_SCALAR_PARTITION_SQL, VECTOR_RESET_SCALAR_PARTITION_SQL, VectorField,
        VectorMetric, VectorOpClass, pdb_vector_type,
    };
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
        MoreLikeThisOptions, ParseOptions, RangeTermRelation, RegexPhraseOptions, all, boost,
        const_score, empty, exists, expand_synonym, fuzzy, fuzzy_term, fuzzy_with,
        match_conjunction, match_conjunction_array, match_disjunction, match_disjunction_array,
        match_query, more_like_this_doc, more_like_this_id, parse, parse_with_field, phrase,
        phrase_array, phrase_prefix, phrase_tokens, query, range, range_bound, range_expr,
        range_term, range_term_bound, range_term_expr, range_term_value, regex, regex_phrase, slop,
        table_search, term, term_set, tokenize,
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
    pub use crate::version::{
        MIN_PG_SEARCH_VERSION, TARGET_PG_SEARCH_VERSION, ensure_pg_search_version,
        pg_search_version_meets_floor,
    };
}

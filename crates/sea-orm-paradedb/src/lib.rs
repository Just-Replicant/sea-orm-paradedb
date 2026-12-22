//! ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) integration for SeaORM 2.0 and SeaQuery 1.0.
//!
//! Re-exports the pure SQL/DDL layer from [`sea_query_paradedb`] alongside
//! SeaORM migration helpers under the `migration` feature.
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

pub mod error;
#[cfg(feature = "migration")]
pub mod migration;

#[cfg(feature = "macros")]
pub use sea_orm_paradedb_macros as macros;

pub use sea_query_paradedb::indexing;
pub use sea_query_paradedb::synonym;
pub use sea_query_paradedb::tokenizer;
pub use sea_query_paradedb::version;

pub use error::{ParadeDbError, ValidationError};
pub use sea_query_paradedb::{
    MIN_PG_SEARCH_VERSION, TARGET_PG_SEARCH_VERSION, ensure_pg_search_version,
    pg_search_version_meets_floor,
};

/// Common imports for ParadeDB indexing, tokenizers, and migrations.
pub mod prelude {
    pub use crate::error::{ParadeDbError, ValidationError};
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
    pub use crate::synonym::{
        SynonymIndexCreateStatement, SynonymTableCreateStatement, SynonymTableDropStatement,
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

//! ParadeDB (`pg_search` 0.28.3+) integration for SeaORM 2.0 and SeaQuery 1.0.
//!
//! Re-exports the pure SQL/DDL layer from [`sea_query_paradedb`] alongside
//! SeaORM migration helpers under the `migration` feature.

#![warn(missing_docs)]

pub mod error;
#[cfg(feature = "migration")]
pub mod migration;

#[cfg(feature = "macros")]
pub use sea_orm_paradedb_macros as macros;

pub use sea_query_paradedb::indexing;
pub use sea_query_paradedb::synonym;
pub use sea_query_paradedb::tokenizer;

pub use error::{ParadeDbError, ValidationError};

/// Common imports for ParadeDB indexing, tokenizers, and migrations.
pub mod prelude {
    pub use crate::error::{ParadeDbError, ValidationError};
    pub use crate::indexing::{
        MAX_INDEX_COLUMNS, ParadeDbField, ParadeDbIndex, ParadeDbIndexAlterStatement,
        ParadeDbIndexCreateStatement, ParadeDbIndexDropStatement, ParadeDbIndexOptions,
        ParadeDbReindexStatement, Quantization, VECTOR_ALLOW_SCALAR_PARTITION_SQL, VectorField,
        VectorMetric, VectorOpClass, pdb_vector_type,
    };
    #[cfg(feature = "migration")]
    pub use crate::migration::ParadeDbSchemaManagerExt;
    pub use crate::synonym::{SynonymIndexCreateStatement, SynonymTableCreateStatement};
    pub use crate::tokenizer::{
        ChineseCompatibleOptions, ChineseConvert, EdgeNgramOptions, FieldOptions, IcuOptions,
        JiebaOptions, LinderaLanguage, LinderaOptions, LiteralNormalizedOptions, LiteralOptions,
        NgramOptions, RecordOption, RegexPatternOptions, SimpleOptions, SourceCodeOptions,
        TokenChar, TokenFilters, Tokenizer, UnicodeWordsOptions, WhitespaceOptions,
    };
}

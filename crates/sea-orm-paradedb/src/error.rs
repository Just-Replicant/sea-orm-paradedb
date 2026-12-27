//! Error types for `sea-orm-paradedb`.
//!
//! ```
//! use sea_orm_paradedb::{ParadeDbError, ValidationError, validation_to_db_err};
//!
//! let validation = ValidationError::UnknownTokenizer("nope".into());
//! let err = ParadeDbError::from(validation.clone());
//! assert!(matches!(err, ParadeDbError::Validation(_)));
//! let db_err = validation_to_db_err(validation);
//! assert!(db_err.to_string().contains("unknown ParadeDB tokenizer"));
//! ```

pub use sea_query_paradedb::ValidationError;

use sea_orm::DbErr;
use thiserror::Error;

/// Unified error type wrapping ParadeDB builder validation errors and SeaORM database errors.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ParadeDbError {
    /// A ParadeDB tokenizer, index DDL, or query builder rejected invalid input.
    #[error(transparent)]
    Validation(#[from] ValidationError),

    /// An underlying SeaORM database error.
    #[error(transparent)]
    Database(#[from] DbErr),
}

impl From<ParadeDbError> for DbErr {
    fn from(err: ParadeDbError) -> Self {
        match err {
            ParadeDbError::Validation(v) => validation_to_db_err(v),
            ParadeDbError::Database(db) => db,
        }
    }
}

/// Converts a [`ValidationError`] into a SeaORM [`DbErr::Custom`].
#[must_use]
pub fn validation_to_db_err(err: ValidationError) -> DbErr {
    DbErr::Custom(format!("ParadeDB validation error: {err}"))
}

//! SeaORM 2.0 entity field types and `ColumnType` helpers for `pdb.vector(N)`
//! and pgvector `halfvec`, `sparsevec`, and `bit` columns.
//!
//! ```
//! use sea_orm_paradedb::types::{PdbVector, pdb_vector_column_type};
//!
//! let v = PdbVector::new_checked(vec![0.1, 0.2, 0.3], 3).unwrap();
//! assert_eq!(v.to_literal().unwrap(), "[0.1,0.2,0.3]");
//! let col_ty = pdb_vector_column_type(3).unwrap();
//! assert!(format!("{col_ty:?}").contains("pdb.vector(3)"));
//! ```

use sea_orm::sea_query::{
    Alias, ArrayType, ColumnType, Nullable, SeaRc, Value, ValueType, ValueTypeErr,
};
use sea_orm::{ColIdx, QueryResult, TryGetError, TryGetable};
use serde::{Deserialize, Serialize};

use crate::error::ValidationError;
use crate::indexing::{MAX_VECTOR_DIMENSIONS, pdb_vector_type};
use crate::vector::{IntoPdbVector, VectorRhs};

pub use sea_query_paradedb::vector::{PdbBitVec, PdbHalfVec, PdbSparseVec};

/// SeaORM entity field type representing a ParadeDB native `pdb.vector(N)` embedding.
///
/// Round-trips as PostgreSQL vector text (`[0.1,0.2,0.3]`) and binds into
/// ParadeDB distance operators via [`IntoPdbVector`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PdbVector {
    values: Vec<f32>,
}

impl PdbVector {
    /// Constructs a [`PdbVector`] after validating that it is non-empty and all components are finite.
    pub fn new(values: Vec<f32>) -> Result<Self, ValidationError> {
        validate_components(&values)?;
        Ok(Self { values })
    }

    /// Constructs a [`PdbVector`] and verifies that `values.len() == expected_dims`.
    pub fn new_checked(values: Vec<f32>, expected_dims: usize) -> Result<Self, ValidationError> {
        if values.len() != expected_dims {
            return Err(ValidationError::DimensionMismatch {
                expected: expected_dims,
                actual: values.len(),
            });
        }
        Self::new(values)
    }

    /// Parses a PostgreSQL `pdb.vector` text literal (`[0.1,0.2,0.3]`).
    pub fn parse_literal(literal: &str) -> Result<Self, ValidationError> {
        let trimmed = literal.trim();
        let inner = trimmed
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or_else(|| {
                ValidationError::InvalidVectorOrder(format!(
                    "invalid pdb.vector literal: {literal:?}"
                ))
            })?;
        if inner.trim().is_empty() {
            return Err(ValidationError::InvalidVectorOrder(
                "empty pdb.vector literal".to_string(),
            ));
        }
        let mut values = Vec::new();
        for part in inner.split(',') {
            let v: f32 = part.trim().parse().map_err(|_| {
                ValidationError::InvalidVectorOrder(format!(
                    "invalid f32 in pdb.vector literal: {part:?}"
                ))
            })?;
            values.push(v);
        }
        Self::new(values)
    }

    /// Formats as a PostgreSQL vector text literal (`[0.1,0.2,0.3]`).
    pub fn to_literal(&self) -> Result<String, ValidationError> {
        validate_components(&self.values)?;
        let mut out = String::with_capacity(self.values.len() * 8 + 2);
        out.push('[');
        for (i, v) in self.values.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&v.to_string());
        }
        out.push(']');
        Ok(out)
    }

    /// Verifies that this vector has exactly `expected_dims` dimensions.
    pub fn ensure_dimensions(&self, expected_dims: usize) -> Result<(), ValidationError> {
        if self.values.len() != expected_dims {
            return Err(ValidationError::DimensionMismatch {
                expected: expected_dims,
                actual: self.values.len(),
            });
        }
        Ok(())
    }

    /// Returns the underlying `f32` components.
    #[must_use]
    pub fn as_slice(&self) -> &[f32] {
        &self.values
    }

    /// Consumes this wrapper and returns the inner `Vec<f32>`.
    #[must_use]
    pub fn into_vec(self) -> Vec<f32> {
        self.values
    }

    /// Returns the number of dimensions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.values.len()
    }

    /// Returns `true` if the vector has zero components.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

fn validate_components(values: &[f32]) -> Result<(), ValidationError> {
    if values.is_empty() || values.len() > MAX_VECTOR_DIMENSIONS as usize {
        return Err(ValidationError::InvalidVectorDimensions(
            <u32 as TryFrom<usize>>::try_from(values.len()).unwrap_or(u32::MAX),
        ));
    }
    for &v in values {
        if !v.is_finite() {
            return Err(ValidationError::InvalidVectorOrder(format!(
                "non-finite vector component: {v}"
            )));
        }
    }
    Ok(())
}

impl IntoPdbVector for PdbVector {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self.values)
    }
}

impl IntoPdbVector for &PdbVector {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self.values.clone())
    }
}

impl From<PdbVector> for Value {
    fn from(v: PdbVector) -> Self {
        let lit = v.to_literal().unwrap_or_else(|_| "[]".to_string());
        Value::String(Some(lit))
    }
}

impl TryGetable for PdbVector {
    fn try_get_by<I: ColIdx>(res: &QueryResult, index: I) -> Result<Self, TryGetError> {
        let text: String = res.try_get_by(index)?;
        Self::parse_literal(&text).map_err(|err| {
            TryGetError::DbErr(sea_orm::DbErr::Type(format!("invalid PdbVector: {err}")))
        })
    }
}

impl ValueType for PdbVector {
    fn try_from(v: Value) -> Result<Self, ValueTypeErr> {
        match v {
            Value::String(Some(s)) => Self::parse_literal(&s).map_err(|_| ValueTypeErr),
            _ => Err(ValueTypeErr),
        }
    }

    fn type_name() -> String {
        stringify!(PdbVector).to_owned()
    }

    fn array_type() -> ArrayType {
        ArrayType::String
    }

    fn column_type() -> ColumnType {
        ColumnType::Custom(SeaRc::new(Alias::new("pdb.vector")))
    }
}

impl Nullable for PdbVector {
    fn null() -> Value {
        Value::String(None)
    }
}

impl std::fmt::Display for PdbVector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let lit = self.to_literal().map_err(|_| std::fmt::Error)?;
        f.write_str(&lit)
    }
}

/// Returns the SeaQuery `ColumnType::Custom` for a ParadeDB `pdb.vector(dim)` column.
///
/// Validates `1..=MAX_VECTOR_DIMENSIONS` (16,000).
pub fn pdb_vector_column_type(dimensions: u32) -> Result<sea_query::ColumnType, ValidationError> {
    let type_name = pdb_vector_type(dimensions)?;
    Ok(sea_query::ColumnType::Custom(sea_query::SeaRc::new(
        sea_query::Alias::new(type_name),
    )))
}

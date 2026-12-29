//! Keyset (`SearchAfter`) pagination and Top-K `OFFSET` cap validation.
//!
//! Deep `OFFSET` on Top-K queries degrades search performance because ParadeDB
//! must materialize and discard `OFFSET + LIMIT` rows. First pages may use
//! `OFFSET` up to [`DEFAULT_MAX_TOP_K_OFFSET`] (1000); deeper pages use
//! [`SearchAfter`] keyset predicates that preserve Top-K pushdown.
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::page::{SearchAfter, SearchAfterKey, SortDirection};
//!
//! let after = SearchAfter::new()
//!     .key(Expr::col(Alias::new("rating")), SortDirection::Desc, SearchAfterKey::Int(4))
//!     .key(Expr::col(Alias::new("id")), SortDirection::Asc, SearchAfterKey::Int(42));
//! let pred = after.to_expr().unwrap();
//! let (sql, _) = Query::select().column(Alias::new("id")).from(Alias::new("mock_items")).and_where(pred).build(PostgresQueryBuilder);
//! assert!(sql.contains("rating"));
//! assert!(sql.contains("id"));
//! ```

use sea_query::{Expr, ExprTrait, Value};

use crate::error::ValidationError;

/// Default maximum allowed `OFFSET` on ParadeDB Top-K queries.
pub const DEFAULT_MAX_TOP_K_OFFSET: u64 = 1_000;

/// Validates that a Top-K `OFFSET` does not exceed `max_offset`.
pub fn validate_offset(offset: u64, max_offset: u64) -> Result<(), ValidationError> {
    if offset > max_offset {
        return Err(ValidationError::OffsetExceedsCap {
            offset,
            max: max_offset,
        });
    }
    Ok(())
}

/// Sort direction for a keyset pagination column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    /// Ascending (`>` for next page).
    Asc,
    /// Descending (`<` for next page).
    Desc,
}

/// Typed cursor value from the last row of the previous page.
#[derive(Debug, Clone, PartialEq)]
pub enum SearchAfterKey {
    /// 64-bit signed integer key (e.g. `id`, `rating`).
    Int(i64),
    /// 32-bit signed integer key.
    Int32(i32),
    /// 64-bit floating-point key (e.g. BM25 score or distance).
    Float(f64),
    /// 32-bit floating-point key.
    Float32(f32),
    /// Text key (must use byte-ordered collation / `literal` tokenizer for Top-K).
    Text(String),
    /// Boolean key.
    Bool(bool),
}

impl SearchAfterKey {
    fn to_value(&self) -> Result<Value, ValidationError> {
        match self {
            Self::Int(v) => Ok(Value::BigInt(Some(*v))),
            Self::Int32(v) => Ok(Value::Int(Some(*v))),
            Self::Float(v) => {
                if !v.is_finite() {
                    return Err(ValidationError::InvalidSearchAfter(format!(
                        "non-finite float cursor key: {v}"
                    )));
                }
                Ok(Value::Double(Some(*v)))
            }
            Self::Float32(v) => {
                if !v.is_finite() {
                    return Err(ValidationError::InvalidSearchAfter(format!(
                        "non-finite f32 cursor key: {v}"
                    )));
                }
                Ok(Value::Float(Some(*v)))
            }
            Self::Text(s) => Ok(Value::String(Some(s.clone()))),
            Self::Bool(b) => Ok(Value::Bool(Some(*b))),
        }
    }
}

/// Single sort key entry in a [`SearchAfter`] cursor.
#[derive(Debug, Clone)]
struct SearchAfterEntry {
    expr: Expr,
    direction: SortDirection,
    value: SearchAfterKey,
}

/// Keyset (`search_after`) pagination builder that emits a lexicographic
/// comparison predicate `(k1 <op> v1) OR (k1 = v1 AND k2 <op> v2) OR ...`
/// so ParadeDB preserves Top-K pushdown without deep `OFFSET`.
#[derive(Debug, Clone, Default)]
pub struct SearchAfter {
    entries: Vec<SearchAfterEntry>,
}

impl SearchAfter {
    /// Creates an empty keyset cursor builder.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a sort key expression, its sort direction, and the last row's value.
    #[must_use]
    pub fn key(mut self, expr: Expr, direction: SortDirection, value: SearchAfterKey) -> Self {
        self.entries.push(SearchAfterEntry {
            expr,
            direction,
            value,
        });
        self
    }

    /// Returns the number of sort keys in this cursor.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no sort keys have been added.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Builds the lexicographic keyset `WHERE` predicate.
    pub fn to_expr(&self) -> Result<Expr, ValidationError> {
        if self.entries.is_empty() {
            return Err(ValidationError::InvalidSearchAfter(
                "SearchAfter requires at least one sort key".to_string(),
            ));
        }

        let mut values = Vec::with_capacity(self.entries.len());
        for entry in &self.entries {
            values.push(entry.value.to_value()?);
        }

        let mut disjunction: Option<Expr> = None;
        for i in 0..self.entries.len() {
            let entry = &self.entries[i];
            let strict_cmp = match entry.direction {
                SortDirection::Asc => entry.expr.clone().gt(Expr::val(values[i].clone())),
                SortDirection::Desc => entry.expr.clone().lt(Expr::val(values[i].clone())),
            };

            let mut branch = strict_cmp;
            for j in (0..i).rev() {
                let eq = self.entries[j]
                    .expr
                    .clone()
                    .eq(Expr::val(values[j].clone()));
                branch = eq.and(branch);
            }

            disjunction = Some(match disjunction {
                None => branch,
                Some(acc) => acc.or(branch),
            });
        }

        Ok(disjunction.expect("entries is non-empty"))
    }
}

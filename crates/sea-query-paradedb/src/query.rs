//! Typed `PdbQuery` wrapper for the right-hand side of ParadeDB's `@@@` operator.
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::search::{self, ParseOptions};
//!
//! let parsed = search::parse("running shoes", ParseOptions::default()).unwrap();
//! let (sql, _) = Query::select()
//!     .column(Alias::new("id"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("description")).pdb_search(parsed))
//!     .build(PostgresQueryBuilder);
//! assert!(sql.contains("@@@"));
//! assert!(sql.contains("pdb.parse"));
//! ```

use sea_query::Expr;

use crate::error::ValidationError;
use crate::expr::{
    FuzzyOptions, apply_boost_cast, apply_const_cast, apply_fuzzy_cast, apply_slop_cast,
    apply_tokenizer_cast,
};
use crate::proximity::ProximityExpr;
use crate::tokenizer::Tokenizer;

/// Typed right-hand side for ParadeDB's `@@@` operator.
///
/// Constructed by query builders in [`crate::search`] (such as `all()`, `parse(...)`,
/// `regex(...)`, `more_like_this_id(...)`), converted from a [`ProximityExpr`],
/// or wrapped from a raw SeaQuery [`Expr`] such as a synonym `pdb.expand` subquery.
/// Supports chaining ParadeDB modifier casts (`::pdb.boost`, `::pdb.const`, `::pdb.fuzzy`,
/// `::pdb.slop`, and search-time tokenizer casts).
#[derive(Debug, Clone, PartialEq)]
pub struct PdbQuery {
    expr: Expr,
}

impl PdbQuery {
    /// Wraps a raw SeaQuery [`Expr`] as a [`PdbQuery`].
    #[must_use]
    pub fn from_expr(expr: Expr) -> Self {
        Self { expr }
    }

    /// Consumes this query and returns the underlying SeaQuery [`Expr`].
    #[must_use]
    pub fn into_expr(self) -> Expr {
        self.expr
    }

    /// Borrows the underlying SeaQuery [`Expr`].
    #[must_use]
    pub fn as_expr(&self) -> &Expr {
        &self.expr
    }

    /// Multiplies this query's BM25 score contribution via `::pdb.boost(factor)`.
    ///
    /// `factor` must be finite and within ParadeDB's documented range `-2048..=2048`.
    pub fn boost(self, factor: f32) -> Result<Self, ValidationError> {
        Ok(Self {
            expr: apply_boost_cast(self.expr, factor)?,
        })
    }

    /// Replaces this query's BM25 score with a constant via `::pdb.const(score)`.
    pub fn const_score(self, score: f32) -> Result<Self, ValidationError> {
        Ok(Self {
            expr: apply_const_cast(self.expr, score)?,
        })
    }

    /// Adds fuzzy edit distance via `::pdb.fuzzy(distance)` (`0..=2`).
    pub fn fuzzy(self, distance: u8) -> Result<Self, ValidationError> {
        Ok(Self {
            expr: apply_fuzzy_cast(self.expr, FuzzyOptions::new(distance))?,
        })
    }

    /// Adds fuzzy matching with full options via `::pdb.fuzzy(distance, ...)`.
    pub fn fuzzy_with(self, options: FuzzyOptions) -> Result<Self, ValidationError> {
        Ok(Self {
            expr: apply_fuzzy_cast(self.expr, options)?,
        })
    }

    /// Allows phrase slop via `::pdb.slop(distance)`.
    #[must_use]
    pub fn slop(self, distance: u32) -> Self {
        Self {
            expr: apply_slop_cast(self.expr, distance),
        }
    }

    /// Overrides the search-time tokenizer via `::<tokenizer>`.
    pub fn with_tokenizer(self, tokenizer: &Tokenizer) -> Result<Self, ValidationError> {
        Ok(Self {
            expr: apply_tokenizer_cast(self.expr, tokenizer)?,
        })
    }

    /// Combines two `PdbQuery` expressions with SQL `AND` inside parentheses.
    #[must_use]
    pub fn and(self, other: impl Into<Self>) -> Self {
        let other = other.into();
        Self {
            expr: Expr::cust_with_exprs("($1 AND $2)", [self.expr, other.expr]),
        }
    }

    /// Combines two `PdbQuery` expressions with SQL `OR` inside parentheses.
    #[must_use]
    pub fn or(self, other: impl Into<Self>) -> Self {
        let other = other.into();
        Self {
            expr: Expr::cust_with_exprs("($1 OR $2)", [self.expr, other.expr]),
        }
    }

    /// Negates a `PdbQuery` expression with SQL `NOT`.
    #[must_use]
    #[allow(clippy::should_implement_trait)]
    pub fn not(self) -> Self {
        Self {
            expr: Expr::cust_with_exprs("(NOT $1)", [self.expr]),
        }
    }
}

impl From<PdbQuery> for Expr {
    fn from(query: PdbQuery) -> Self {
        query.expr
    }
}

impl From<ProximityExpr> for PdbQuery {
    fn from(prox: ProximityExpr) -> Self {
        Self {
            expr: prox.into_rhs_expr(),
        }
    }
}

impl From<Expr> for PdbQuery {
    fn from(expr: Expr) -> Self {
        Self::from_expr(expr)
    }
}

impl std::ops::Not for PdbQuery {
    type Output = Self;

    fn not(self) -> Self::Output {
        PdbQuery::not(self)
    }
}

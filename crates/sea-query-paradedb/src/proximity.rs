//! ParadeDB proximity query builders (`##`, `##>`, `pdb.prox_*`, `pdb.proximity*`).
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::proximity::{prox_not, prox_term};
//!
//! let running = prox_term("running").unwrap();
//! let shoes = prox_term("shoes").unwrap();
//! let boots = prox_term("boots").unwrap();
//! let prox = running.within_ordered(2, prox_not(shoes, boots, Some(1), None));
//! let (sql, _) = Query::select()
//!     .column(Alias::new("id"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("description")).pdb_search(prox))
//!     .build(PostgresQueryBuilder);
//! assert!(sql.contains("##>"));
//! assert!(sql.contains("pdb.prox_not"));
//! ```

use sea_query::Expr;

use crate::error::ValidationError;
use crate::expr::{OP_PROXIMITY, OP_PROXIMITY_ORD};
use crate::query::PdbQuery;

/// ParadeDB proximity single-term function (`pdb.prox_term`).
pub const FN_PROX_TERM: &str = "pdb.prox_term";
/// ParadeDB proximity regex function (`pdb.prox_regex`).
pub const FN_PROX_REGEX: &str = "pdb.prox_regex";
/// ParadeDB proximity array function (`pdb.prox_array`).
pub const FN_PROX_ARRAY: &str = "pdb.prox_array";
/// ParadeDB unordered proximity clause function (`pdb.prox_clause`).
pub const FN_PROX_CLAUSE: &str = "pdb.prox_clause";
/// ParadeDB ordered proximity clause function (`pdb.prox_clause_in_order`).
pub const FN_PROX_CLAUSE_IN_ORDER: &str = "pdb.prox_clause_in_order";
/// ParadeDB proximity exclusion function (`pdb.prox_not`).
pub const FN_PROX_NOT: &str = "pdb.prox_not";
/// ParadeDB proximity query function (`pdb.proximity`).
pub const FN_PROXIMITY: &str = "pdb.proximity";
/// ParadeDB ordered proximity query function (`pdb.proximity_in_order`).
pub const FN_PROXIMITY_IN_ORDER: &str = "pdb.proximity_in_order";

/// Composable ParadeDB proximity expression for `##`, `##>`, and `pdb.prox_*`.
///
/// Converts directly into a [`PdbQuery`] for use with `col.pdb_search(...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProximityExpr {
    expr: Expr,
    needs_parens: bool,
}

impl ProximityExpr {
    /// Creates a proximity term from a bound text value (for use with `##` / `##>`).
    ///
    /// Rejects empty or whitespace-only terms.
    pub fn term(term: impl Into<String>) -> Result<Self, ValidationError> {
        let term = crate::search::require_query_text(term.into())?;
        Ok(Self {
            expr: Expr::val(term),
            needs_parens: false,
        })
    }

    /// Wraps a term in `pdb.prox_term($1)`.
    ///
    /// Rejects empty or whitespace-only terms.
    pub fn prox_term(term: impl Into<String>) -> Result<Self, ValidationError> {
        let term = crate::search::require_query_text(term.into())?;
        Ok(Self {
            expr: Expr::cust_with_exprs(format!("{FN_PROX_TERM}($1)"), [Expr::val(term)]),
            needs_parens: false,
        })
    }

    /// Creates a regex proximity term via `pdb.prox_regex(pattern[, max_expansions])`.
    pub fn regex(
        pattern: impl Into<String>,
        max_expansions: Option<u32>,
    ) -> Result<Self, ValidationError> {
        let pattern = pattern.into();
        crate::search::validate_regex_pattern(&pattern)?;
        if let Some(0) = max_expansions {
            return Err(ValidationError::InvalidMaxExpansion {
                option: "max_expansions",
                value: 0,
            });
        }
        let expr = match max_expansions {
            Some(max) => Expr::cust_with_exprs(
                format!("{FN_PROX_REGEX}($1, $2)"),
                [Expr::val(pattern), Expr::val(max as i32)],
            ),
            None => Expr::cust_with_exprs(format!("{FN_PROX_REGEX}($1)"), [Expr::val(pattern)]),
        };
        Ok(Self {
            expr,
            needs_parens: false,
        })
    }

    /// Creates a variadic proximity array via `pdb.prox_array(c1, c2, ...)`.
    pub fn array<I, T>(clauses: I) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = T>,
        T: Into<Self>,
    {
        let exprs: Vec<Expr> = clauses
            .into_iter()
            .map(|c| c.into().into_rhs_expr())
            .collect();
        if exprs.is_empty() {
            return Err(ValidationError::EmptyProximityArray);
        }
        let placeholders: Vec<String> = (1..=exprs.len()).map(|i| format!("${i}")).collect();
        let sql = format!("{FN_PROX_ARRAY}({})", placeholders.join(", "));
        Ok(Self {
            expr: Expr::cust_with_exprs(sql, exprs),
            needs_parens: false,
        })
    }

    /// Chains an unordered proximity operator: `self ## distance ## rhs`.
    #[must_use]
    pub fn within(self, distance: u32, rhs: impl Into<Self>) -> Self {
        self.chain_op(OP_PROXIMITY, distance, rhs.into())
    }

    /// Chains an ordered proximity operator: `self ##> distance ##> rhs`.
    #[must_use]
    pub fn within_ordered(self, distance: u32, rhs: impl Into<Self>) -> Self {
        self.chain_op(OP_PROXIMITY_ORD, distance, rhs.into())
    }

    /// Excludes matches near `exclude` via `pdb.prox_not(...)`.
    #[must_use]
    pub fn exclude(
        self,
        exclude: impl Into<Self>,
        pre_distance: Option<u32>,
        post_distance: Option<u32>,
    ) -> Self {
        prox_not(self, exclude, pre_distance, post_distance)
    }

    /// Converts this proximity expression into a [`PdbQuery`].
    #[must_use]
    pub fn into_query(self) -> PdbQuery {
        PdbQuery::from(self)
    }

    /// Returns the underlying [`Expr`], parenthesizing operator chains so they
    /// bind cleanly as the right-hand side of `@@@` or nested clauses.
    #[must_use]
    pub fn into_rhs_expr(self) -> Expr {
        if self.needs_parens {
            Expr::cust_with_exprs("($1)", [self.expr])
        } else {
            self.expr
        }
    }

    /// Consumes this proximity expression and returns the raw unparenthesized [`Expr`].
    #[must_use]
    pub fn into_expr(self) -> Expr {
        self.expr
    }

    fn chain_op(self, op: &str, distance: u32, rhs: Self) -> Self {
        let rhs_expr = rhs.into_rhs_expr();
        let expr = Expr::cust_with_exprs(
            format!("$1 {op} $2 {op} $3"),
            [self.expr, Expr::val(distance as i32), rhs_expr],
        );
        Self {
            expr,
            needs_parens: true,
        }
    }
}

impl From<ProximityExpr> for Expr {
    fn from(prox: ProximityExpr) -> Self {
        prox.into_rhs_expr()
    }
}

/// Builds `pdb.prox_term(term)`.
///
/// Rejects empty or whitespace-only terms.
pub fn prox_term(term: impl Into<String>) -> Result<ProximityExpr, ValidationError> {
    ProximityExpr::prox_term(term)
}

/// Builds `pdb.prox_regex(pattern[, max_expansions])`.
pub fn prox_regex(
    pattern: impl Into<String>,
    max_expansions: Option<u32>,
) -> Result<ProximityExpr, ValidationError> {
    ProximityExpr::regex(pattern, max_expansions)
}

/// Builds `pdb.prox_array(clauses...)`.
pub fn prox_array<I, T>(clauses: I) -> Result<ProximityExpr, ValidationError>
where
    I: IntoIterator<Item = T>,
    T: Into<ProximityExpr>,
{
    ProximityExpr::array(clauses)
}

/// Builds `pdb.prox_clause(left, distance, right)` (unordered).
#[must_use]
pub fn prox_clause(
    left: impl Into<ProximityExpr>,
    distance: u32,
    right: impl Into<ProximityExpr>,
) -> ProximityExpr {
    let expr = Expr::cust_with_exprs(
        format!("{FN_PROX_CLAUSE}($1, $2, $3)"),
        [
            left.into().into_rhs_expr(),
            Expr::val(distance as i32),
            right.into().into_rhs_expr(),
        ],
    );
    ProximityExpr {
        expr,
        needs_parens: false,
    }
}

/// Builds `pdb.prox_clause_in_order(left, distance, right)` (ordered).
#[must_use]
pub fn prox_clause_in_order(
    left: impl Into<ProximityExpr>,
    distance: u32,
    right: impl Into<ProximityExpr>,
) -> ProximityExpr {
    let expr = Expr::cust_with_exprs(
        format!("{FN_PROX_CLAUSE_IN_ORDER}($1, $2, $3)"),
        [
            left.into().into_rhs_expr(),
            Expr::val(distance as i32),
            right.into().into_rhs_expr(),
        ],
    );
    ProximityExpr {
        expr,
        needs_parens: false,
    }
}

/// Builds `pdb.prox_not(include, exclude[, pre_distance => ...][, post_distance => ...])`.
#[must_use]
pub fn prox_not(
    include: impl Into<ProximityExpr>,
    exclude: impl Into<ProximityExpr>,
    pre_distance: Option<u32>,
    post_distance: Option<u32>,
) -> ProximityExpr {
    let mut args = vec![
        include.into().into_rhs_expr(),
        exclude.into().into_rhs_expr(),
    ];
    let mut parts = vec!["$1".to_string(), "$2".to_string()];

    if let Some(pre) = pre_distance {
        args.push(Expr::val(pre as i32));
        parts.push(format!("pre_distance => ${}", args.len()));
    }
    if let Some(post) = post_distance {
        args.push(Expr::val(post as i32));
        parts.push(format!("post_distance => ${}", args.len()));
    }

    let sql = format!("{FN_PROX_NOT}({})", parts.join(", "));
    ProximityExpr {
        expr: Expr::cust_with_exprs(sql, args),
        needs_parens: false,
    }
}

/// Builds `pdb.proximity(clause)`.
#[must_use]
pub fn proximity(clause: impl Into<ProximityExpr>) -> PdbQuery {
    let expr = Expr::cust_with_exprs(
        format!("{FN_PROXIMITY}($1)"),
        [clause.into().into_rhs_expr()],
    );
    PdbQuery::from_expr(expr)
}

/// Builds `pdb.proximity(left, distance, right)` (unordered).
#[must_use]
pub fn proximity_clause(
    left: impl Into<ProximityExpr>,
    distance: u32,
    right: impl Into<ProximityExpr>,
) -> PdbQuery {
    let expr = Expr::cust_with_exprs(
        format!("{FN_PROXIMITY}($1, $2, $3)"),
        [
            left.into().into_rhs_expr(),
            Expr::val(distance as i32),
            right.into().into_rhs_expr(),
        ],
    );
    PdbQuery::from_expr(expr)
}

/// Builds `pdb.proximity_in_order(left, distance, right)` (ordered).
#[must_use]
pub fn proximity_in_order(
    left: impl Into<ProximityExpr>,
    distance: u32,
    right: impl Into<ProximityExpr>,
) -> PdbQuery {
    let expr = Expr::cust_with_exprs(
        format!("{FN_PROXIMITY_IN_ORDER}($1, $2, $3)"),
        [
            left.into().into_rhs_expr(),
            Expr::val(distance as i32),
            right.into().into_rhs_expr(),
        ],
    );
    PdbQuery::from_expr(expr)
}

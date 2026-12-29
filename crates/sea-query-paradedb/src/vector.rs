//! Vector distance operators (`<->`, `<=>`, `<#>`), `ASC NULLS LAST` ordering,
//! unfiltered ANN shapes, outer-query distance thresholds, and Top-K tiebreaker validation.
//!
//! # Examples
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::vector::{self, UnfilteredAnnShape};
//! use sea_query_paradedb::indexing::VectorMetric;
//!
//! let dist = Expr::col(Alias::new("embedding"))
//!     .try_cosine_distance(vec![0.1_f32, 0.2, 0.3])
//!     .unwrap();
//! let mut select = Query::select();
//! select
//!     .column(Alias::new("id"))
//!     .expr_as(dist.clone(), Alias::new("distance"))
//!     .from(Alias::new("mock_items"));
//! vector::order_by_distance(&mut select, dist, [Alias::new("id")], 5).unwrap();
//!
//! let (sql, values) = select.build(PostgresQueryBuilder);
//! assert!(sql.contains("<=>"));
//! assert!(sql.contains("NULLS LAST"));
//! assert_eq!(values.0.len(), 3);
//! ```

use sea_query::{
    Alias, Expr, ExprTrait, IntoColumnRef, IntoTableRef, NullOrdering, Order, PostgresQueryBuilder,
    Query, SelectStatement, SubQueryStatement,
};

use crate::error::ValidationError;
use crate::expr::ParadeDbExpr;
use crate::indexing::{MAX_VECTOR_DIMENSIONS, VectorMetric, VectorOpClass};
use crate::scoring::{select_has_limit, select_has_score, sql_has_score};
use crate::search;
use crate::tokenizer::validate_alias;

/// Euclidean (L2) vector distance operator (`<->`).
pub const OP_L2_DISTANCE: &str = "<->";

/// Cosine vector distance operator (`<=>`).
pub const OP_COSINE_DISTANCE: &str = "<=>";

/// Negative inner product vector distance operator (`<#>`).
pub const OP_INNER_PRODUCT: &str = "<#>";

/// Maximum number of indexed tiebreaker columns allowed after a vector distance `ORDER BY` key.
pub const MAX_VECTOR_TIEBREAKERS: usize = 4;

/// Maximum number of `ORDER BY` columns pushed down by ParadeDB field Top-K.
pub const MAX_FIELD_TOP_K_KEYS: usize = 3;

/// The two valid unfiltered nearest-neighbor (ANN) query shapes in ParadeDB 0.28.4+.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum UnfilteredAnnShape {
    /// Shape A: omit `WHERE` entirely, ordering by `distance ASC NULLS LAST, id LIMIT k`.
    NoWhere,
    /// Shape B (default in 0.3.0): include `WHERE key @@@ pdb.all()`, ordering by
    /// `distance ASC NULLS LAST, id LIMIT k`, so aggregate and hybrid branches share one shape.
    #[default]
    PdbAll,
}

/// Right-hand side of a vector distance operator (`<->`, `<=>`, `<#>`).
///
/// # `pdb.vector` vs `pgvector` (`vector`) casting
///
/// Bare Rust collections (`Vec<f32>`, `&[f32]`, `[f32; N]`, `Vec<f64>`, `&[f64]`) convert into
/// [`VectorRhs::ParadeDb`] and cast to `$1::pdb.vector` (ParadeDB's native vector type).
///
/// If your column uses `pgvector` (`vector(N)` with `vector_*_ops`), wrap the query vector with
/// [`pgvector_rhs`], [`PgVector`], [`distance_with_opclass`] with [`VectorOpClass::PgVector`],
/// or [`expr_rhs`] (for a bound `pgvector::Vector` when the `vector` Cargo feature is enabled)
/// so PostgreSQL receives `$1::vector` instead of `$1::pdb.vector`.
#[derive(Debug, Clone)]
pub enum VectorRhs {
    /// Bound vector literal cast to `pdb.vector` (`$1::pdb.vector`).
    ParadeDb(Vec<f32>),
    /// Bound vector literal cast to pgvector `vector` (`$1::vector`).
    PgVector(Vec<f32>),
    /// Non-correlated scalar subquery returning a query vector.
    Subquery(Box<SelectStatement>),
    /// Pre-built SeaQuery expression (e.g. a bound `pgvector::Vector` value).
    Expr(Expr),
}

/// Explicit wrapper for a ParadeDB native `pdb.vector` right-hand side (`$1::pdb.vector`).
#[derive(Debug, Clone, PartialEq)]
pub struct ParadeDbVector(pub Vec<f32>);

impl IntoPdbVector for ParadeDbVector {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self.0)
    }
}

/// Explicit wrapper for a `pgvector` `vector` right-hand side (`$1::vector`).
///
/// Use this wrapper (or [`pgvector_rhs`]) when querying a `vector(N)` column indexed with
/// `vector_*_ops` instead of ParadeDB's native `pdb.vector(N)` type.
#[derive(Debug, Clone, PartialEq)]
pub struct PgVector(pub Vec<f32>);

impl IntoPdbVector for PgVector {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::PgVector(self.0)
    }
}

impl VectorRhs {
    /// Validates vector components and dimensions, returning the SeaQuery RHS expression.
    pub fn try_into_expr(self) -> Result<Expr, ValidationError> {
        match self {
            Self::ParadeDb(values) => {
                let literal = format_and_validate_vector(&values)?;
                Ok(Expr::cust_with_exprs(
                    "$1::pdb.vector",
                    [Expr::val(literal)],
                ))
            }
            Self::PgVector(values) => {
                let literal = format_and_validate_vector(&values)?;
                Ok(Expr::cust_with_exprs("$1::vector", [Expr::val(literal)]))
            }
            Self::Subquery(select) => Ok(Expr::SubQuery(
                None,
                Box::new(SubQueryStatement::SelectStatement(*select)),
            )),
            Self::Expr(expr) => Ok(expr),
        }
    }

    /// Converts into a SeaQuery RHS expression without returning `Result`.
    ///
    /// # Panics
    ///
    /// Panics if the vector is empty, exceeds 16,000 dimensions, or contains NaN/Inf.
    /// Prefer `try_*` builders when validating untrusted vectors.
    #[must_use]
    pub fn into_expr(self) -> Expr {
        self.try_into_expr()
            .expect("invalid ParadeDB vector; use vector::try_* or vector::cosine_distance for fallible input")
    }
}

/// Types accepted as the right-hand side of vector distance operators.
///
/// Bare `Vec<f32>`, `&[f32]`, `[f32; N]`, `Vec<f64>`, and `&[f64]` always cast to
/// `::pdb.vector`. For `pgvector` (`vector(N)`) columns, pass [`PgVector`],
/// [`pgvector_rhs`], or [`expr_rhs`] instead.
pub trait IntoPdbVector {
    /// Converts `self` into a [`VectorRhs`].
    fn into_pdb_vector(self) -> VectorRhs;
}

impl IntoPdbVector for VectorRhs {
    fn into_pdb_vector(self) -> VectorRhs {
        self
    }
}

impl IntoPdbVector for Vec<f32> {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self)
    }
}

impl IntoPdbVector for &[f32] {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self.to_vec())
    }
}

impl<const N: usize> IntoPdbVector for [f32; N] {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self.to_vec())
    }
}

impl<const N: usize> IntoPdbVector for &[f32; N] {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self.to_vec())
    }
}

impl IntoPdbVector for Vec<f64> {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self.into_iter().map(|v| v as f32).collect())
    }
}

impl IntoPdbVector for &[f64] {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::ParadeDb(self.iter().map(|&v| v as f32).collect())
    }
}

impl IntoPdbVector for SelectStatement {
    fn into_pdb_vector(self) -> VectorRhs {
        VectorRhs::Subquery(Box::new(self))
    }
}

/// Wraps a vector slice or `Vec<f32>` to bind as a pgvector `$1::vector` RHS.
#[must_use]
pub fn pgvector_rhs(values: impl Into<Vec<f32>>) -> VectorRhs {
    VectorRhs::PgVector(values.into())
}

/// Wraps a pre-built SeaQuery expression (e.g. a bound `pgvector::Vector`) as a vector RHS.
#[must_use]
pub fn expr_rhs(expr: Expr) -> VectorRhs {
    VectorRhs::Expr(expr)
}

/// Formats and validates a vector slice for PostgreSQL vector syntax (`[x,y,z]`).
pub fn format_and_validate_vector(values: &[f32]) -> Result<String, ValidationError> {
    if values.is_empty() {
        return Err(ValidationError::InvalidVector(
            "vector must contain at least one dimension".into(),
        ));
    }
    if values.len() > MAX_VECTOR_DIMENSIONS as usize {
        return Err(ValidationError::InvalidVector(format!(
            "vector has {} dimensions, exceeding maximum of {MAX_VECTOR_DIMENSIONS}",
            values.len()
        )));
    }
    let mut out = String::with_capacity(values.len() * 6 + 2);
    out.push('[');
    for (idx, &v) in values.iter().enumerate() {
        if !v.is_finite() {
            return Err(ValidationError::InvalidVector(format!(
                "vector element at index {idx} is not finite ({v})"
            )));
        }
        if idx > 0 {
            out.push(',');
        }
        if v == 0.0 {
            out.push('0');
        } else {
            out.push_str(&v.to_string());
        }
    }
    out.push(']');
    Ok(out)
}

/// Emits a validated L2 distance expression: `col <-> rhs`.
pub fn l2_distance(
    col: impl IntoColumnRef,
    rhs: impl IntoPdbVector,
) -> Result<Expr, ValidationError> {
    distance_expr(Expr::col(col), VectorMetric::L2, rhs)
}

/// Emits a validated cosine distance expression: `col <=> rhs`.
pub fn cosine_distance(
    col: impl IntoColumnRef,
    rhs: impl IntoPdbVector,
) -> Result<Expr, ValidationError> {
    distance_expr(Expr::col(col), VectorMetric::Cosine, rhs)
}

/// Emits a validated negative inner-product expression: `col <#> rhs`.
pub fn inner_product(
    col: impl IntoColumnRef,
    rhs: impl IntoPdbVector,
) -> Result<Expr, ValidationError> {
    distance_expr(Expr::col(col), VectorMetric::InnerProduct, rhs)
}

/// Emits a validated distance expression for the given [`VectorMetric`].
pub fn distance(
    col: impl IntoColumnRef,
    metric: VectorMetric,
    rhs: impl IntoPdbVector,
) -> Result<Expr, ValidationError> {
    distance_expr(Expr::col(col), metric, rhs)
}

/// Emits a validated distance expression using the specified [`VectorOpClass`] cast
/// (`::pdb.vector` for [`VectorOpClass::ParadeDb`], `::vector` for [`VectorOpClass::PgVector`]).
pub fn distance_with_opclass(
    col: impl IntoColumnRef,
    metric: VectorMetric,
    opclass: VectorOpClass,
    values: impl Into<Vec<f32>>,
) -> Result<Expr, ValidationError> {
    let rhs = match opclass {
        VectorOpClass::ParadeDb => VectorRhs::ParadeDb(values.into()),
        VectorOpClass::PgVector => VectorRhs::PgVector(values.into()),
    };
    distance_expr(Expr::col(col), metric, rhs)
}

/// Emits a distance expression against a non-correlated scalar subquery.
pub fn distance_subquery(
    col: impl IntoColumnRef,
    metric: VectorMetric,
    subquery: SelectStatement,
) -> Result<Expr, ValidationError> {
    distance_expr(
        Expr::col(col),
        metric,
        VectorRhs::Subquery(Box::new(subquery)),
    )
}

/// Emits a validated vector distance expression for an arbitrary LHS [`Expr`].
pub fn distance_expr(
    lhs: Expr,
    metric: VectorMetric,
    rhs: impl IntoPdbVector,
) -> Result<Expr, ValidationError> {
    let rhs_expr = rhs.into_pdb_vector().try_into_expr()?;
    let op = metric.operator();
    Ok(Expr::cust_with_exprs(
        format!("($1 {op} $2)"),
        [lhs, rhs_expr],
    ))
}

/// Appends `ORDER BY distance_expr ASC NULLS LAST, <tiebreakers ASC...> LIMIT <limit>` to `select`.
///
/// ParadeDB uses the vector index only when `ORDER BY <distance> ... LIMIT <k>` is present.
///
/// Validates:
/// - `limit >= 1` ([`ValidationError::MissingVectorLimit`]).
/// - No `pdb.score(...)` / `pdb.explain_score(...)` is present on `select`
///   ([`ValidationError::ScoreAndVectorOrderUnsupported`]).
/// - No vector distance predicate is present in `WHERE`
///   ([`ValidationError::WhereVectorDistanceUnsupported`]).
/// - At least 1 indexed tiebreaker column (such as `id`) and at most 4 tiebreakers are supplied
///   ([`ValidationError::InvalidVectorOrder`], [`ValidationError::TooManyVectorTiebreakers`]).
pub fn order_by_distance<I, C>(
    select: &mut SelectStatement,
    distance_expr: Expr,
    tiebreakers: I,
    limit: u64,
) -> Result<(), ValidationError>
where
    I: IntoIterator<Item = C>,
    C: IntoColumnRef,
{
    if limit == 0 {
        return Err(ValidationError::MissingVectorLimit);
    }
    if select_has_score(select) {
        return Err(ValidationError::ScoreAndVectorOrderUnsupported);
    }
    validate_no_where_vector_distance(select)?;
    let tiebreaks: Vec<_> = tiebreakers
        .into_iter()
        .map(IntoColumnRef::into_column_ref)
        .collect();
    if tiebreaks.is_empty() {
        return Err(ValidationError::InvalidVectorOrder(
            "vector distance ORDER BY requires at least one indexed tiebreaker column (such as id)"
                .into(),
        ));
    }
    if tiebreaks.len() > MAX_VECTOR_TIEBREAKERS {
        return Err(ValidationError::TooManyVectorTiebreakers {
            count: tiebreaks.len(),
            max: MAX_VECTOR_TIEBREAKERS,
        });
    }
    select.order_by_expr_with_nulls(distance_expr, Order::Asc, NullOrdering::Last);
    for col in tiebreaks {
        select.order_by(col, Order::Asc);
    }
    select.limit(limit);
    Ok(())
}

/// Builds an unfiltered ANN `SelectStatement` using either [`UnfilteredAnnShape::NoWhere`]
/// (Shape A) or [`UnfilteredAnnShape::PdbAll`] (Shape B).
pub fn unfiltered_ann_select(
    table: impl IntoTableRef,
    key_col: impl IntoColumnRef + Clone,
    vector_col: impl IntoColumnRef,
    metric: VectorMetric,
    query_vec: impl IntoPdbVector,
    shape: UnfilteredAnnShape,
    limit: u64,
) -> Result<SelectStatement, ValidationError> {
    if limit == 0 {
        return Err(ValidationError::MissingVectorLimit);
    }
    let dist = distance(vector_col, metric, query_vec)?;
    let mut select = Query::select();
    select
        .column(key_col.clone())
        .expr_as(dist.clone(), Alias::new("distance"))
        .from(table);
    if shape == UnfilteredAnnShape::PdbAll {
        select.and_where(Expr::col(key_col.clone()).pdb_search(search::all()));
    }
    order_by_distance(&mut select, dist, [key_col], limit)?;
    Ok(select)
}

/// Wraps a Top-K vector `SelectStatement` in an outer query that filters by a distance threshold.
///
/// ParadeDB does not push distance predicates in `WHERE` into the vector index. Take Top-K
/// inside the inner query first, then filter `"distance" < threshold` (or `<=` when `inclusive`)
/// in the outer query.
pub fn filter_distance_threshold(
    inner_top_k: SelectStatement,
    distance_alias: &str,
    max_distance: f64,
    inclusive: bool,
) -> Result<SelectStatement, ValidationError> {
    validate_alias(distance_alias)?;
    if !max_distance.is_finite() {
        return Err(ValidationError::InvalidDistanceThreshold(max_distance));
    }
    if !select_has_limit(&inner_top_k) {
        return Err(ValidationError::MissingVectorLimit);
    }
    validate_select_vector_order(&inner_top_k)?;

    validate_no_where_vector_distance(&inner_top_k)?;

    let sub_alias = Alias::new("pdb_vector_candidates");
    let dist_col = Expr::col((sub_alias.clone(), Alias::new(distance_alias)));
    let pred = if inclusive {
        dist_col.clone().lte(max_distance)
    } else {
        dist_col.clone().lt(max_distance)
    };

    let mut outer = Query::select();
    outer
        .expr(Expr::cust("*"))
        .from_subquery(inner_top_k, sub_alias)
        .and_where(pred)
        .order_by_expr(dist_col, Order::Asc);
    Ok(outer)
}

/// Validates that a field Top-K `ORDER BY` has at most [`MAX_FIELD_TOP_K_KEYS`] (3) columns.
pub fn validate_field_top_k_keys(count: usize) -> Result<(), ValidationError> {
    if count > MAX_FIELD_TOP_K_KEYS {
        return Err(ValidationError::TooManyTopKOrderKeys {
            count,
            max: MAX_FIELD_TOP_K_KEYS,
        });
    }
    Ok(())
}

/// Returns `true` if the rendered SQL contains any ParadeDB vector distance operator
/// (`<->`, `<=>`, or `<#>`).
#[must_use]
pub fn select_has_vector_distance(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_vector_distance(&sql)
}

/// Returns `true` if the rendered SQL contains a top-level `WHERE` clause.
#[must_use]
pub fn select_has_where(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_where(&sql)
}

/// Returns `true` if `sql` contains a top-level `WHERE` clause outside quotes and parentheses.
#[must_use]
pub(crate) fn sql_has_where(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;

    while i < bytes.len() {
        if in_single {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if bytes[i] == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    i += 2;
                    continue;
                }
                in_double = false;
            }
            i += 1;
            continue;
        }
        match bytes[i] {
            b'\'' => in_single = true,
            b'"' => in_double = true,
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => {
                let prev_ok =
                    i == 0 || (!bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_');
                if prev_ok && starts_with_keyword_ci(&sql[i..], "WHERE") {
                    return true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// Returns `true` if the rendered SQL's top-level `ORDER BY` contains a vector distance
/// operator (`<->`, `<=>`, or `<#>`).
#[must_use]
pub fn select_has_vector_order(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_vector_order(&sql)
}

/// Returns `true` if `sql`'s top-level `ORDER BY` contains a vector distance operator.
#[must_use]
pub(crate) fn sql_has_vector_order(sql: &str) -> bool {
    extract_top_level_order_by(sql).is_some_and(sql_has_vector_distance)
}

/// Returns `true` if `sql` contains a vector distance operator (`<->`, `<=>`, `<#>`).
#[must_use]
pub(crate) fn sql_has_vector_distance(sql: &str) -> bool {
    let stripped = strip_sql_quotes(sql);
    stripped.contains(OP_L2_DISTANCE)
        || stripped.contains(OP_COSINE_DISTANCE)
        || stripped.contains(OP_INNER_PRODUCT)
}

/// Returns `true` if the rendered SQL has a vector distance operator inside its `WHERE` clause.
#[must_use]
pub fn select_has_where_vector_distance(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_where_vector_distance(&sql)
}

pub(crate) fn sql_has_where_vector_distance(sql: &str) -> bool {
    let stripped = strip_sql_quotes(sql);
    let upper = stripped.to_ascii_uppercase();
    let Some(where_pos) = upper.find(" WHERE ") else {
        return false;
    };
    let after_where = &stripped[where_pos + 7..];
    let upper_after = &upper[where_pos + 7..];
    let end = [" ORDER BY ", " GROUP BY ", " LIMIT ", " OFFSET "]
        .iter()
        .filter_map(|kw| upper_after.find(kw))
        .min()
        .unwrap_or(after_where.len());
    let where_clause = &after_where[..end];
    where_clause.contains(OP_L2_DISTANCE)
        || where_clause.contains(OP_COSINE_DISTANCE)
        || where_clause.contains(OP_INNER_PRODUCT)
}

/// Rejects any `SelectStatement` that places a vector distance operator (`<->`, `<=>`, `<#>`)
/// inside its `WHERE` clause.
pub fn validate_no_where_vector_distance(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, _) = select.build(PostgresQueryBuilder);
    validate_sql_no_where_vector_distance(&sql)
}

pub(crate) fn validate_sql_no_where_vector_distance(sql: &str) -> Result<(), ValidationError> {
    if sql_has_where_vector_distance(sql) {
        return Err(ValidationError::WhereVectorDistanceUnsupported);
    }
    Ok(())
}

/// Returns the number of top-level `ORDER BY` keys in `sql` (or `0` if there is no `ORDER BY`).
#[must_use]
pub(crate) fn sql_order_by_key_count(sql: &str) -> usize {
    extract_top_level_order_by(sql).map_or(0, |clause| split_top_level_commas(clause).len())
}

/// Rejects any `SelectStatement` that combines `pdb.score` / `pdb.explain_score`
/// with a vector distance operator (`<->`, `<=>`, `<#>`).
pub fn validate_no_score_and_vector(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, _) = select.build(PostgresQueryBuilder);
    validate_sql_no_score_and_vector(&sql)
}

pub(crate) fn validate_sql_no_score_and_vector(sql: &str) -> Result<(), ValidationError> {
    if sql_has_score(sql) && sql_has_vector_distance(sql) {
        return Err(ValidationError::ScoreAndVectorOrderUnsupported);
    }
    Ok(())
}

/// Validates vector `ORDER BY` pushdown rules on a `SelectStatement`:
///
/// - Rejects mixing `pdb.score` / `pdb.explain_score` with a vector distance.
/// - If `ORDER BY` contains a vector distance operator:
///   - Requires a top-level `LIMIT`.
///   - Requires the distance to be the first `ORDER BY` key, ascending, with `NULLS LAST`
///     (rejects `DESC` and `NULLS FIRST`).
///   - Rejects more than 4 tiebreaker keys (5 total `ORDER BY` keys).
pub fn validate_select_vector_order(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, _) = select.build(PostgresQueryBuilder);
    validate_sql_vector_order(&sql)
}

pub(crate) fn validate_sql_vector_order(sql: &str) -> Result<(), ValidationError> {
    validate_sql_no_score_and_vector(sql)?;
    validate_sql_no_where_vector_distance(sql)?;
    let Some(order_clause) = extract_top_level_order_by(sql) else {
        return Ok(());
    };
    if !sql_has_vector_distance(order_clause) {
        return Ok(());
    }
    let keys = split_top_level_commas(order_clause);
    if keys.is_empty() {
        return Ok(());
    }
    let first = keys[0].trim();
    if !sql_has_vector_distance(first) {
        return Err(ValidationError::InvalidVectorOrder(
            "vector distance must be the first ORDER BY key".into(),
        ));
    }
    let first_upper = strip_sql_quotes(first).to_ascii_uppercase();
    if first_upper.contains(" DESC") {
        return Err(ValidationError::InvalidVectorOrder(
            "vector distance ORDER BY must be ASC, not DESC".into(),
        ));
    }
    if first_upper.contains("NULLS FIRST") {
        return Err(ValidationError::InvalidVectorOrder(
            "vector distance ORDER BY must use NULLS LAST, not NULLS FIRST".into(),
        ));
    }
    if !first_upper.contains("NULLS LAST") {
        return Err(ValidationError::InvalidVectorOrder(
            "vector distance ORDER BY must explicitly specify NULLS LAST".into(),
        ));
    }
    let tiebreaker_count = keys.len().saturating_sub(1);
    if tiebreaker_count > MAX_VECTOR_TIEBREAKERS {
        return Err(ValidationError::TooManyVectorTiebreakers {
            count: tiebreaker_count,
            max: MAX_VECTOR_TIEBREAKERS,
        });
    }
    Ok(())
}

fn strip_sql_quotes(sql: &str) -> String {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        if in_single {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if bytes[i] == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    i += 2;
                    continue;
                }
                in_double = false;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'\'' {
            in_single = true;
            out.push(' ');
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            in_double = true;
            out.push(' ');
            i += 1;
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn extract_top_level_order_by(sql: &str) -> Option<&str> {
    let bytes = sql.as_bytes();
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;
    let mut order_start = None;

    while i < bytes.len() {
        if in_single {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if bytes[i] == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    i += 2;
                    continue;
                }
                in_double = false;
            }
            i += 1;
            continue;
        }
        match bytes[i] {
            b'\'' => in_single = true,
            b'"' => in_double = true,
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => {
                let rest = &sql[i..];
                if order_start.is_none() && starts_with_keyword_ci(rest, "ORDER BY") {
                    order_start = Some(i + "ORDER BY".len());
                    i += "ORDER BY".len();
                    continue;
                }
                if let Some(start) = order_start
                    && (starts_with_keyword_ci(rest, "LIMIT")
                        || starts_with_keyword_ci(rest, "OFFSET")
                        || starts_with_keyword_ci(rest, "FETCH")
                        || starts_with_keyword_ci(rest, "FOR"))
                {
                    return Some(sql[start..i].trim());
                }
            }
            _ => {}
        }
        i += 1;
    }
    order_start.map(|s| sql[s..].trim())
}

fn starts_with_keyword_ci(rest: &str, keyword: &str) -> bool {
    if rest.len() < keyword.len() {
        return false;
    }
    let Some(prefix) = rest.get(..keyword.len()) else {
        return false;
    };
    if !prefix.eq_ignore_ascii_case(keyword) {
        return false;
    }
    rest.as_bytes()
        .get(keyword.len())
        .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
}

fn split_top_level_commas(clause: &str) -> Vec<&str> {
    let bytes = clause.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0usize;
    while i < bytes.len() {
        if in_single {
            if bytes[i] == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if bytes[i] == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    i += 2;
                    continue;
                }
                in_double = false;
            }
            i += 1;
            continue;
        }
        match bytes[i] {
            b'\'' => in_single = true,
            b'"' => in_double = true,
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(&clause[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start <= clause.len() {
        let tail = clause[start..].trim();
        if !tail.is_empty() {
            parts.push(tail);
        }
    }
    parts
}

/// Wraps a non-correlated scalar [`SelectStatement`] returning a query vector
/// (e.g. `(SELECT embedding FROM items WHERE id = $1)`).
///
/// On `pg_search` 0.28.5+, scalar-subquery vectors are also valid in joins and chunked search.
#[must_use]
pub fn scalar_subquery_rhs(subquery: SelectStatement) -> VectorRhs {
    VectorRhs::Subquery(Box::new(subquery))
}

/// Rust wrapper for pgvector `halfvec(N)` values with dimension checks and literal formatting.
///
/// Note: ParadeDB's ANN pushdown for `halfvec` is gated behind a runtime capability probe.
#[derive(Debug, Clone, PartialEq)]
pub struct PdbHalfVec(pub Vec<f32>);

impl PdbHalfVec {
    /// Constructs a validated `PdbHalfVec` with an explicit dimension check.
    pub fn new_checked(values: Vec<f32>, expected_dims: usize) -> Result<Self, ValidationError> {
        if values.len() != expected_dims {
            return Err(ValidationError::DimensionMismatch {
                expected: expected_dims,
                actual: values.len(),
            });
        }
        let _ = format_and_validate_vector(&values)?;
        Ok(Self(values))
    }

    /// Formats as a PostgreSQL `halfvec` literal (`[0.1,0.2,...]`).
    pub fn to_literal(&self) -> Result<String, ValidationError> {
        format_and_validate_vector(&self.0)
    }

    /// Builds a SeaQuery expression `$1::halfvec`.
    pub fn to_expr(&self) -> Result<Expr, ValidationError> {
        let lit = self.to_literal()?;
        Ok(Expr::cust_with_exprs("$1::halfvec", [Expr::val(lit)]))
    }

    /// Builds `<col> <op> $1::halfvec` for the given [`VectorMetric`].
    pub fn distance_from<C: IntoColumnRef>(
        &self,
        col: C,
        metric: VectorMetric,
    ) -> Result<Expr, ValidationError> {
        let rhs = self.to_expr()?;
        Ok(Expr::cust_with_exprs(
            format!("$1 {} $2", metric.operator()),
            [Expr::col(col), rhs],
        ))
    }
}

/// Rust wrapper for pgvector `sparsevec(N)` values (`{idx:val,...}/dims`, 1-based indices).
#[derive(Debug, Clone, PartialEq)]
pub struct PdbSparseVec {
    /// Total vector dimensionality.
    pub dimensions: usize,
    /// Non-zero `(1-based index, value)` entries.
    pub entries: Vec<(usize, f32)>,
}

impl PdbSparseVec {
    /// Constructs a validated `PdbSparseVec`.
    pub fn new(dimensions: usize, entries: Vec<(usize, f32)>) -> Result<Self, ValidationError> {
        if dimensions == 0 || dimensions > MAX_VECTOR_DIMENSIONS as usize {
            return Err(ValidationError::InvalidVectorDimensions(
                u32::try_from(dimensions).unwrap_or(u32::MAX),
            ));
        }
        for &(idx, val) in &entries {
            if idx == 0 || idx > dimensions {
                return Err(ValidationError::DimensionMismatch {
                    expected: dimensions,
                    actual: idx,
                });
            }
            if !val.is_finite() {
                return Err(ValidationError::InvalidVectorOrder(format!(
                    "non-finite sparsevec component at index {idx}: {val}"
                )));
            }
        }
        Ok(Self {
            dimensions,
            entries,
        })
    }

    /// Formats as a pgvector `sparsevec` literal (`{1:0.5,3:1.2}/10`).
    #[must_use]
    pub fn to_literal(&self) -> String {
        let inner: Vec<String> = self
            .entries
            .iter()
            .map(|(i, v)| format!("{i}:{v}"))
            .collect();
        format!("{{{}}}/{}", inner.join(","), self.dimensions)
    }

    /// Builds a SeaQuery expression `$1::sparsevec`.
    #[must_use]
    pub fn to_expr(&self) -> Expr {
        Expr::cust_with_exprs("$1::sparsevec", [Expr::val(self.to_literal())])
    }

    /// Builds `<col> <op> $1::sparsevec` for the given [`VectorMetric`].
    #[must_use]
    pub fn distance_from<C: IntoColumnRef>(&self, col: C, metric: VectorMetric) -> Expr {
        Expr::cust_with_exprs(
            format!("$1 {} $2", metric.operator()),
            [Expr::col(col), self.to_expr()],
        )
    }
}

/// Rust wrapper for PostgreSQL / pgvector `bit(N)` binary vector values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdbBitVec(pub String);

impl PdbBitVec {
    /// Constructs a validated `PdbBitVec` from a string of `'0'` and `'1'` characters.
    pub fn new(bits: impl Into<String>, expected_dims: usize) -> Result<Self, ValidationError> {
        let bits = bits.into();
        if bits.len() != expected_dims {
            return Err(ValidationError::DimensionMismatch {
                expected: expected_dims,
                actual: bits.len(),
            });
        }
        if bits.is_empty() || !bits.bytes().all(|b| b == b'0' || b == b'1') {
            return Err(ValidationError::InvalidVectorOrder(
                "bit vector must contain only '0' and '1' characters".to_string(),
            ));
        }
        Ok(Self(bits))
    }

    /// Returns the raw bit string literal.
    #[must_use]
    pub fn to_literal(&self) -> &str {
        &self.0
    }

    /// Builds a SeaQuery expression `$1::bit(N)`.
    #[must_use]
    pub fn to_expr(&self) -> Expr {
        Expr::cust_with_exprs(
            format!("$1::bit({})", self.0.len()),
            [Expr::val(self.0.clone())],
        )
    }

    /// Builds Hamming distance `<col> <~> $1::bit(N)`.
    #[must_use]
    pub fn hamming_distance_from<C: IntoColumnRef>(&self, col: C) -> Expr {
        Expr::cust_with_exprs("$1 <~> $2", [Expr::col(col), self.to_expr()])
    }

    /// Builds Jaccard distance `<col> <%> $1::bit(N)`.
    #[must_use]
    pub fn jaccard_distance_from<C: IntoColumnRef>(&self, col: C) -> Expr {
        Expr::cust_with_exprs("$1 <%> $2", [Expr::col(col), self.to_expr()])
    }
}

/// Parsed metrics from ParadeDB's `EXPLAIN (ANALYZE, VERBOSE)` `Vector Search` group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VectorExplainMetrics {
    /// Number of segments searched (if reported).
    pub segments: Option<u64>,
    /// Number of clusters probed (if reported).
    pub clusters_probed: Option<u64>,
    /// Stop reason reported by adaptive probing (if reported).
    pub stop_reason: Option<String>,
    /// Number of rows scored (if reported).
    pub rows_scored: Option<u64>,
}

impl VectorExplainMetrics {
    /// Parses the `Vector Search` lines from an `EXPLAIN (ANALYZE, VERBOSE)` text plan.
    #[must_use]
    pub fn parse_from_explain(plan_text: &str) -> Self {
        let mut out = Self::default();
        for line in plan_text.lines() {
            let trimmed = line.trim();
            let lower = trimmed.to_ascii_lowercase();
            if lower.contains("segments") && out.segments.is_none() {
                out.segments = extract_first_u64_after_colon(trimmed);
            }
            if lower.contains("clusters probed") && out.clusters_probed.is_none() {
                out.clusters_probed = extract_first_u64_after_colon(trimmed);
            }
            if lower.contains("stop reason") && out.stop_reason.is_none() {
                out.stop_reason = trimmed
                    .split_once(':')
                    .map(|(_, rhs)| rhs.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
            if lower.contains("rows scored") && out.rows_scored.is_none() {
                out.rows_scored = extract_first_u64_after_colon(trimmed);
            }
        }
        out
    }
}

fn extract_first_u64_after_colon(line: &str) -> Option<u64> {
    let (_, rhs) = line.split_once(':')?;
    let digits: String = rhs
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

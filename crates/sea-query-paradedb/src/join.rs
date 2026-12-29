//! ParadeDB join pushdown helpers (`ParadeDB Join Scan`).
//!
//! ParadeDB accelerates `JOIN` queries when every participating table has a ParadeDB index,
//! the query has a ParadeDB search operator or vector distance `ORDER BY`, all join/filter/
//! `ORDER BY` columns are indexed (text and JSON fields must be `columnar`), and
//! row-returning joins include a `LIMIT`.
//!
//! # Examples
//!
//! ```
//! use sea_query::{Alias, Expr, ExprTrait, Order, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::join;
//!
//! let combined_score = join::score_sum((Alias::new("items"), Alias::new("id")), (Alias::new("brands"), Alias::new("id")));
//! let mut select = Query::select();
//! select
//!     .column((Alias::new("items"), Alias::new("id")))
//!     .expr_as(combined_score.clone(), Alias::new("score"))
//!     .from(Alias::new("items"))
//!     .inner_join(
//!         Alias::new("brands"),
//!         Expr::col((Alias::new("items"), Alias::new("brand_id")))
//!             .equals((Alias::new("brands"), Alias::new("id"))),
//!     )
//!     .and_where(
//!         Expr::col((Alias::new("items"), Alias::new("description"))).pdb_match_any("shoes"),
//!     )
//!     .and_where(Expr::col((Alias::new("brands"), Alias::new("name"))).pdb_match_any("acme"))
//!     .order_by_expr(combined_score, Order::Desc)
//!     .limit(10);
//!
//! join::require_limit(&select).unwrap();
//! let (sql, _) = select.build(PostgresQueryBuilder);
//! assert!(sql.contains("pdb.score"));
//! assert!(sql.contains("LIMIT"));
//! ```

use sea_query::{ColumnRef, Expr, ExprTrait, IntoColumnRef, PostgresQueryBuilder, SelectStatement};

use crate::error::ValidationError;
use crate::indexing::VectorMetric;
use crate::scoring::{self, select_has_limit, select_has_paradedb_predicate};
use crate::tokenizer::format_f64;
use crate::vector::{
    MAX_VECTOR_TIEBREAKERS, select_has_vector_order, validate_no_score_and_vector,
    validate_no_where_vector_distance, validate_select_vector_order,
};

/// A `(left_table, left_col)` to `(right_table, right_col)` join key pair.
pub type JoinKeyPair = ((String, String), (String, String));

/// Supported PostgreSQL join types for ParadeDB join pushdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JoinType {
    /// `INNER JOIN`.
    Inner,
    /// `LEFT [OUTER] JOIN`.
    Left,
    /// `RIGHT [OUTER] JOIN`.
    Right,
    /// `FULL [OUTER] JOIN`.
    Full,
    /// `CROSS JOIN`.
    Cross,
    /// Semi-join (`EXISTS` / `IN`).
    Semi,
    /// Anti-join (`NOT EXISTS` / `NOT IN`).
    Anti,
}

/// Score-based `ORDER BY` metadata recorded on [`JoinPushdown`].
#[derive(Debug, Clone, PartialEq)]
pub struct JoinScoreOrder {
    /// Participating table key columns and their positive weights.
    pub terms: Vec<(String, String, f64)>,
    /// Whether unmatched outer-join rows wrap `pdb.score(...)` in `COALESCE(..., 0)`.
    pub outer_coalesce: bool,
}

/// Vector distance `ORDER BY` metadata recorded on [`JoinPushdown`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinVectorOrder {
    /// Table owning the vector column.
    pub table: String,
    /// Vector column name.
    pub column: String,
    /// Vector distance metric.
    pub metric: VectorMetric,
    /// Tiebreaker `(table, column)` pairs; every tiebreaker must belong to `table`.
    pub tiebreakers: Vec<(String, String)>,
}

/// Declarative descriptor and validator for ParadeDB join pushdown queries.
///
/// Records participating indexed tables, indexed join keys, `LIMIT`, and either a score
/// or vector distance ordering (never both).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JoinPushdown {
    tables: Vec<String>,
    join_keys: Vec<JoinKeyPair>,
    join_type: Option<JoinType>,
    limit: Option<u64>,
    is_aggregate: bool,
    score_order: Option<JoinScoreOrder>,
    vector_order: Option<JoinVectorOrder>,
}

impl JoinPushdown {
    /// Creates an empty join pushdown descriptor.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a participating table that has a ParadeDB index.
    #[must_use]
    pub fn table(mut self, name: impl Into<String>) -> Self {
        self.tables.push(name.into());
        self
    }

    /// Sets the join type.
    #[must_use]
    pub const fn join_type(mut self, join_type: JoinType) -> Self {
        self.join_type = Some(join_type);
        self
    }

    /// Records an indexed join key pair `(left_table.left_col = right_table.right_col)`.
    #[must_use]
    pub fn join_key(
        mut self,
        left_table: impl Into<String>,
        left_col: impl Into<String>,
        right_table: impl Into<String>,
        right_col: impl Into<String>,
    ) -> Self {
        self.join_keys.push((
            (left_table.into(), left_col.into()),
            (right_table.into(), right_col.into()),
        ));
        self
    }

    /// Records the row-returning `LIMIT`.
    #[must_use]
    pub const fn limit(mut self, limit: u64) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Marks this join as an aggregate / `GROUP BY` join (which does not require `LIMIT`).
    #[must_use]
    pub const fn aggregate_only(mut self, is_aggregate: bool) -> Self {
        self.is_aggregate = is_aggregate;
        self
    }

    /// Records a score-ordered join across one or more tables.
    #[must_use]
    pub fn score_order(mut self, order: JoinScoreOrder) -> Self {
        self.score_order = Some(order);
        self
    }

    /// Records a vector-distance-ordered join.
    #[must_use]
    pub fn vector_order(mut self, order: JoinVectorOrder) -> Self {
        self.vector_order = Some(order);
        self
    }

    /// Returns the recorded participating tables.
    #[must_use]
    pub fn tables(&self) -> &[String] {
        &self.tables
    }

    /// Returns the recorded join keys.
    #[must_use]
    pub fn join_keys(&self) -> &[JoinKeyPair] {
        &self.join_keys
    }

    /// Returns the recorded `LIMIT`, if any.
    #[must_use]
    pub const fn limit_value(&self) -> Option<u64> {
        self.limit
    }

    /// Validates all ParadeDB join pushdown invariants on this descriptor.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.tables.len() < 2 {
            return Err(ValidationError::InvalidJoinConfig(
                "JoinPushdown requires at least two participating tables".into(),
            ));
        }
        for t in &self.tables {
            if t.trim().is_empty() {
                return Err(ValidationError::InvalidJoinConfig(
                    "participating table name must not be empty".into(),
                ));
            }
        }
        if self.join_keys.is_empty() {
            return Err(ValidationError::InvalidJoinConfig(
                "JoinPushdown requires at least one indexed join key pair (.join_key(...))".into(),
            ));
        }
        for ((lt, lc), (rt, rc)) in &self.join_keys {
            if lt.trim().is_empty()
                || lc.trim().is_empty()
                || rt.trim().is_empty()
                || rc.trim().is_empty()
            {
                return Err(ValidationError::InvalidJoinConfig(
                    "join key table and column names must not be empty".into(),
                ));
            }
            if !self.tables.iter().any(|t| t == lt) || !self.tables.iter().any(|t| t == rt) {
                return Err(ValidationError::InvalidJoinConfig(format!(
                    "join key tables ({lt:?}, {rt:?}) must be registered via .table(...)"
                )));
            }
        }
        if !self.is_aggregate {
            match self.limit {
                Some(0) => {
                    return Err(ValidationError::InvalidJoinConfig(
                        "join LIMIT must be >= 1".into(),
                    ));
                }
                None => return Err(ValidationError::MissingJoinLimit),
                Some(_) => {}
            }
        }
        if self.score_order.is_some() && self.vector_order.is_some() {
            return Err(ValidationError::ScoreAndVectorOrderUnsupported);
        }
        if let Some(score) = &self.score_order {
            if score.terms.is_empty() {
                return Err(ValidationError::InvalidJoinConfig(
                    "JoinScoreOrder requires at least one score term".into(),
                ));
            }
            for (table, col, weight) in &score.terms {
                if table.trim().is_empty() || col.trim().is_empty() {
                    return Err(ValidationError::InvalidJoinConfig(
                        "JoinScoreOrder table and column names must not be empty".into(),
                    ));
                }
                validate_positive_weight(*weight)?;
            }
        }
        if let Some(vec_order) = &self.vector_order {
            if !matches!(
                self.join_type,
                None | Some(JoinType::Inner | JoinType::Semi)
            ) {
                return Err(ValidationError::InvalidJoinConfig(
                    "vector distance ORDER BY join pushdown is only supported on INNER or SEMI joins in ParadeDB 0.28.4+"
                        .into(),
                ));
            }
            if vec_order.table.trim().is_empty() || vec_order.column.trim().is_empty() {
                return Err(ValidationError::InvalidJoinConfig(
                    "JoinVectorOrder table and column names must not be empty".into(),
                ));
            }
            if vec_order.tiebreakers.len() > MAX_VECTOR_TIEBREAKERS {
                return Err(ValidationError::TooManyVectorTiebreakers {
                    count: vec_order.tiebreakers.len(),
                    max: MAX_VECTOR_TIEBREAKERS,
                });
            }
            for (tb_table, tb_col) in &vec_order.tiebreakers {
                if tb_col.trim().is_empty() {
                    return Err(ValidationError::InvalidJoinConfig(
                        "JoinVectorOrder tiebreaker column must not be empty".into(),
                    ));
                }
                if tb_table != &vec_order.table {
                    return Err(ValidationError::JoinVectorTiebreakTableMismatch {
                        vector_table: vec_order.table.clone(),
                        tiebreak_table: tb_table.clone(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Validates both this descriptor and a concrete SeaQuery [`SelectStatement`].
    ///
    /// Enforces:
    /// - All descriptor invariants via [`Self::validate`] (at least two tables, at least one
    ///   indexed join key pair, valid score/vector ordering).
    /// - A real `JOIN` clause on `select`.
    /// - Declared join key columns appear in the rendered SQL.
    /// - A ParadeDB search predicate on `select` (remember: **every scored table in a ParadeDB
    ///   join must have its own ParadeDB search predicate**, such as `col ||| ...` or
    ///   `id @@@ pdb.all()`, or ParadeDB will reject `pdb.score(...)`), OR a vector distance
    ///   `ORDER BY` (`<->`, `<=>`, `<#>`) in ascending `NULLS LAST` order on an `INNER` or
    ///   `SEMI` join (per ParadeDB 0.28.4+ join pushdown docs; note `pg_search` 0.28.0 did not
    ///   yet push down vector-only joins).
    /// - A top-level `LIMIT` for row-returning joins (aggregate-only joins may omit `LIMIT`).
    /// - No score+vector combination, valid vector `ORDER BY`, and no `WHERE` distance predicate.
    pub fn validate_select(&self, select: &SelectStatement) -> Result<(), ValidationError> {
        self.validate()?;
        let (sql, _) = select.build(PostgresQueryBuilder);
        match self.join_type {
            Some(JoinType::Semi) => {
                if !sql_has_semi_join(&sql) {
                    return Err(ValidationError::InvalidJoinConfig(
                        "ParadeDB SEMI join pushdown requires an IN (SELECT ...) or EXISTS (SELECT ...) subquery predicate"
                            .into(),
                    ));
                }
            }
            Some(JoinType::Anti) => {
                if !sql_has_anti_join(&sql) {
                    return Err(ValidationError::InvalidJoinConfig(
                        "ParadeDB ANTI join pushdown requires a NOT IN (SELECT ...) or NOT EXISTS (SELECT ...) subquery predicate"
                            .into(),
                    ));
                }
            }
            Some(
                JoinType::Inner
                | JoinType::Left
                | JoinType::Right
                | JoinType::Full
                | JoinType::Cross,
            ) => {
                if !sql_has_explicit_join(&sql) {
                    return Err(ValidationError::InvalidJoinConfig(
                        "ParadeDB join pushdown requires a JOIN clause on the query".into(),
                    ));
                }
            }
            None => {
                if !sql_has_join(&sql) {
                    return Err(ValidationError::InvalidJoinConfig(
                        "ParadeDB join pushdown requires a JOIN clause, or a SEMI/ANTI (IN/EXISTS) subquery predicate"
                            .into(),
                    ));
                }
            }
        }
        let has_lexical = select_has_paradedb_predicate(select);
        let has_vector_order = select_has_vector_order(select);
        if !has_lexical && !has_vector_order {
            return Err(ValidationError::MissingParadeDbPredicate {
                context: "ParadeDB join pushdown",
            });
        }
        if has_vector_order
            && (!matches!(
                self.join_type,
                None | Some(JoinType::Inner | JoinType::Semi)
            ) || sql_has_non_inner_or_semi_join(&sql))
        {
            return Err(ValidationError::InvalidJoinConfig(
                "vector distance ORDER BY join pushdown is only supported on INNER or SEMI joins in ParadeDB 0.28.4+"
                    .into(),
            ));
        }
        for ((lt, lc), (rt, rc)) in &self.join_keys {
            let left_col = format!(r#""{lc}""#);
            let right_col = format!(r#""{rc}""#);
            if !sql.contains(&left_col) || !sql.contains(&right_col) {
                return Err(ValidationError::InvalidJoinConfig(format!(
                    "declared join key ({lt}.{lc} = {rt}.{rc}) must appear in the JOIN query"
                )));
            }
        }
        if !self.is_aggregate && !select_has_limit(select) {
            return Err(ValidationError::MissingJoinLimit);
        }
        validate_no_score_and_vector(select)?;
        validate_select_vector_order(select)?;
        validate_no_where_vector_distance(select)?;
        Ok(())
    }
}

/// Validates a row-returning ParadeDB join [`SelectStatement`]:
///
/// - Requires a `JOIN` clause on the query.
/// - Requires either a ParadeDB lexical search predicate (each scored table must carry its own
///   predicate such as `col ||| ...` or `id @@@ pdb.all()`) OR a vector distance `ORDER BY`
///   (`<->`, `<=>`, `<#>`) in ascending `NULLS LAST` order on an `INNER` or `SEMI` join
///   (per ParadeDB 0.28.4+ join pushdown docs; note `pg_search` 0.28.0 did not yet push down
///   vector-only joins).
/// - Requires a top-level `LIMIT` ([`ValidationError::MissingJoinLimit`]).
/// - Rejects score+vector combinations, invalid vector `ORDER BY`, and `WHERE` vector
///   distance predicates.
pub fn require_limit(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, _) = select.build(PostgresQueryBuilder);
    if !sql_has_join(&sql) {
        return Err(ValidationError::InvalidJoinConfig(
            "ParadeDB join pushdown requires a JOIN clause, or a SEMI/ANTI (IN/EXISTS) subquery predicate"
                .into(),
        ));
    }
    let has_lexical = select_has_paradedb_predicate(select);
    let has_vector_order = select_has_vector_order(select);
    if !has_lexical && !has_vector_order {
        return Err(ValidationError::MissingParadeDbPredicate {
            context: "ParadeDB join pushdown",
        });
    }
    if has_vector_order && sql_has_non_inner_or_semi_join(&sql) {
        return Err(ValidationError::InvalidJoinConfig(
            "vector distance ORDER BY join pushdown is only supported on INNER or SEMI joins in ParadeDB 0.28.4+"
                .into(),
        ));
    }
    if !select_has_limit(select) {
        return Err(ValidationError::MissingJoinLimit);
    }
    validate_no_score_and_vector(select)?;
    validate_select_vector_order(select)?;
    validate_no_where_vector_distance(select)?;
    Ok(())
}

fn sql_has_non_inner_or_semi_join(sql: &str) -> bool {
    let upper = strip_single_quoted_literals(sql).to_ascii_uppercase();
    upper.contains(" LEFT JOIN ")
        || upper.contains(" LEFT OUTER JOIN ")
        || upper.contains(" RIGHT JOIN ")
        || upper.contains(" RIGHT OUTER JOIN ")
        || upper.contains(" FULL JOIN ")
        || upper.contains(" FULL OUTER JOIN ")
        || upper.contains(" CROSS JOIN ")
        || sql_has_anti_join(sql)
}

/// Returns `true` if the rendered SQL contains a `JOIN` clause or a ParadeDB
/// `SEMI`/`ANTI` join subquery predicate (`IN (SELECT ...)`, `EXISTS (SELECT ...)`,
/// `NOT IN (SELECT ...)`, or `NOT EXISTS (SELECT ...)`).
#[must_use]
pub fn select_has_join(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_join(&sql)
}

/// Returns `true` if the rendered SQL contains a ParadeDB `SEMI` join shape
/// (`IN (SELECT ...)` or `EXISTS (SELECT ...)`).
#[must_use]
pub fn select_has_semi_join(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_semi_join(&sql)
}

/// Returns `true` if the rendered SQL contains a ParadeDB `ANTI` join shape
/// (`NOT IN (SELECT ...)` or `NOT EXISTS (SELECT ...)`).
#[must_use]
pub fn select_has_anti_join(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_anti_join(&sql)
}

pub(crate) fn sql_has_explicit_join(sql: &str) -> bool {
    let upper = strip_single_quoted_literals(sql).to_ascii_uppercase();
    upper.contains(" JOIN ")
}

pub(crate) fn sql_has_semi_join(sql: &str) -> bool {
    let normalized = normalize_sql_tokens(sql);
    contains_subquery_pred(&normalized, "EXISTS", false)
        || contains_subquery_pred(&normalized, "IN", false)
}

pub(crate) fn sql_has_anti_join(sql: &str) -> bool {
    let normalized = normalize_sql_tokens(sql);
    contains_subquery_pred(&normalized, "EXISTS", true)
        || contains_subquery_pred(&normalized, "IN", true)
}

pub(crate) fn sql_has_join(sql: &str) -> bool {
    sql_has_explicit_join(sql) || sql_has_semi_join(sql) || sql_has_anti_join(sql)
}

fn strip_single_quoted_literals(sql: &str) -> String {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    let mut in_single = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            if b == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_single = false;
                out.push(' ');
            }
            i += 1;
            continue;
        }
        if b == b'\'' {
            in_single = true;
            out.push(' ');
            i += 1;
            continue;
        }
        out.push(b as char);
        i += 1;
    }
    out
}

/// Uppercases SQL outside single-quoted literals and collapses whitespace, inserting
/// spaces around `(` and `)` so token sequences like `NOT IN ( SELECT` can be matched reliably.
fn normalize_sql_tokens(sql: &str) -> String {
    let stripped = strip_single_quoted_literals(sql);
    let mut out = String::with_capacity(stripped.len() + 16);
    let mut prev_space = true;
    for ch in stripped.chars() {
        if ch.is_ascii_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else if ch == '(' || ch == ')' {
            if !prev_space {
                out.push(' ');
            }
            out.push(ch);
            out.push(' ');
            prev_space = true;
        } else {
            out.push(ch.to_ascii_uppercase());
            prev_space = false;
        }
    }
    out
}

/// Checks for `[NOT] <kw> ( SELECT ` in token-normalized SQL.
/// When `negated` is `true`, requires `NOT` immediately before `<kw>`;
/// when `false`, requires `<kw>` NOT preceded by `NOT`.
fn contains_subquery_pred(normalized: &str, kw: &str, negated: bool) -> bool {
    let needle = format!("{kw} ( SELECT ");
    let mut search_from = 0;
    while let Some(rel) = normalized[search_from..].find(&needle) {
        let pos = search_from + rel;
        let boundary_ok = pos == 0 || normalized.as_bytes()[pos - 1] == b' ';
        if boundary_ok {
            let prefix = normalized[..pos].trim_end();
            let preceded_by_not =
                prefix == "NOT" || prefix.ends_with(" NOT") || prefix.ends_with("( NOT");
            if negated == preceded_by_not {
                return true;
            }
        }
        search_from = pos + needle.len();
    }
    false
}

/// Builds a ParadeDB `SEMI` join predicate: `col IN (subquery)`.
#[must_use]
pub fn semi_in(col: impl IntoColumnRef, subquery: SelectStatement) -> Expr {
    Expr::col(col).in_subquery(subquery)
}

/// Builds a ParadeDB `SEMI` join predicate: `EXISTS (subquery)`.
#[must_use]
pub fn semi_exists(subquery: SelectStatement) -> Expr {
    Expr::exists(subquery)
}

/// Builds a ParadeDB `ANTI` join predicate: `col NOT IN (subquery)`.
#[must_use]
pub fn anti_not_in(col: impl IntoColumnRef, subquery: SelectStatement) -> Expr {
    Expr::col(col).not_in_subquery(subquery)
}

/// Builds a ParadeDB `ANTI` join predicate: `NOT EXISTS (subquery)`.
#[must_use]
pub fn anti_not_exists(subquery: SelectStatement) -> Expr {
    Expr::exists(subquery).not()
}

/// Emits `(pdb.score(left_key) + pdb.score(right_key))`.
///
/// Each scored table must have its own ParadeDB search predicate (e.g. `col ||| ...` or
/// `id @@@ pdb.all()`) in `WHERE` so ParadeDB can evaluate both `pdb.score(...)` calls.
/// Prefer `INNER JOIN` when you need `ParadeDB Join Scan` on `pg_search` 0.28.x.
#[must_use]
pub fn score_sum(left_key: impl IntoColumnRef, right_key: impl IntoColumnRef) -> Expr {
    let left = scoring::score(left_key);
    let right = scoring::score(right_key);
    Expr::cust_with_exprs("($1 + $2)", [left, right])
}

/// Emits `(weight * pdb.score(key))` for a positive finite constant `weight`.
pub fn score_weighted(key: impl IntoColumnRef, weight: f64) -> Result<Expr, ValidationError> {
    validate_positive_weight(weight)?;
    let w = format_f64(weight);
    let score = scoring::score(key);
    Ok(Expr::cust_with_exprs(format!("({w} * $1)"), [score]))
}

/// Emits a weighted sum of per-table `pdb.score(...)` expressions:
/// `(w1 * pdb.score(k1) + w2 * pdb.score(k2) + ...)`.
pub fn score_sum_weighted(terms: &[(ColumnRef, f64)]) -> Result<Expr, ValidationError> {
    if terms.is_empty() {
        return Err(ValidationError::InvalidJoinConfig(
            "score_sum_weighted requires at least one (key, weight) term".into(),
        ));
    }
    let mut parts = Vec::with_capacity(terms.len());
    let mut exprs = Vec::with_capacity(terms.len());
    for (idx, (key, weight)) in terms.iter().enumerate() {
        validate_positive_weight(*weight)?;
        let w = format_f64(*weight);
        parts.push(format!("({w} * ${})", idx + 1));
        exprs.push(scoring::score(key.clone()));
    }
    Ok(Expr::cust_with_exprs(
        format!("({})", parts.join(" + ")),
        exprs,
    ))
}

/// Emits `COALESCE(pdb.score(key), 0)` for the nullable side of an outer join.
///
/// Note: every scored table still requires its own ParadeDB search predicate, and on
/// `pg_search` 0.28.x a `LEFT JOIN` with `COALESCE(pdb.score(...), 0)` may fall back to a
/// PostgreSQL hash join instead of `ParadeDB Join Scan`.
#[must_use]
pub fn outer_score(key: impl IntoColumnRef) -> Expr {
    let score = scoring::score(key);
    Expr::cust_with_exprs("COALESCE($1, 0)", [score])
}

/// Emits `(COALESCE(pdb.score(left_key), 0) + COALESCE(pdb.score(right_key), 0))`
/// for outer joins where either side may be unmatched.
#[must_use]
pub fn outer_score_sum(left_key: impl IntoColumnRef, right_key: impl IntoColumnRef) -> Expr {
    let left = outer_score(left_key);
    let right = outer_score(right_key);
    Expr::cust_with_exprs("($1 + $2)", [left, right])
}

/// Emits `(weight * COALESCE(pdb.score(key), 0))` for a positive finite constant `weight`.
pub fn outer_score_weighted(key: impl IntoColumnRef, weight: f64) -> Result<Expr, ValidationError> {
    validate_positive_weight(weight)?;
    let w = format_f64(weight);
    let score = outer_score(key);
    Ok(Expr::cust_with_exprs(format!("({w} * $1)"), [score]))
}

fn validate_positive_weight(weight: f64) -> Result<(), ValidationError> {
    if !weight.is_finite() || weight <= 0.0 {
        return Err(ValidationError::InvalidJoinConfig(format!(
            "join score weight {weight} must be finite and > 0.0"
        )));
    }
    Ok(())
}

/// Builds a "Top-K then join" CTE that runs the ParadeDB Top-K search first inside
/// a materialized CTE (`LIMIT k`), then joins an unindexed enrichment table.
///
/// Use this when the joined table does not have a ParadeDB index.
#[derive(Debug, Clone)]
pub struct TopKThenJoinBuilder {
    cte_name: String,
    top_k_query: SelectStatement,
    join_table: String,
    join_alias: Option<String>,
    join_type: JoinType,
    on_clause: String,
    select_list: Vec<String>,
}

impl TopKThenJoinBuilder {
    /// Creates a new Top-K-then-join CTE builder.
    #[must_use]
    pub fn new(
        cte_name: impl Into<String>,
        top_k_query: SelectStatement,
        join_table: impl Into<String>,
        on_clause: impl Into<String>,
    ) -> Self {
        Self {
            cte_name: cte_name.into(),
            top_k_query,
            join_table: join_table.into(),
            join_alias: None,
            join_type: JoinType::Inner,
            on_clause: on_clause.into(),
            select_list: Vec::new(),
        }
    }

    /// Sets the SQL join type (default: `INNER JOIN`).
    #[must_use]
    pub const fn join_type(mut self, join_type: JoinType) -> Self {
        self.join_type = join_type;
        self
    }

    /// Sets an optional alias for the joined table.
    #[must_use]
    pub fn join_alias(mut self, alias: impl Into<String>) -> Self {
        self.join_alias = Some(alias.into());
        self
    }

    /// Appends a projection expression to the outer `SELECT` list.
    #[must_use]
    pub fn select_expr(mut self, expr_sql: impl Into<String>) -> Self {
        self.select_list.push(expr_sql.into());
        self
    }

    /// Builds `(sql, values)`.
    pub fn build_sql(self) -> Result<(String, sea_query::Values), ValidationError> {
        if self.cte_name.trim().is_empty()
            || self.join_table.trim().is_empty()
            || self.on_clause.trim().is_empty()
        {
            return Err(ValidationError::InvalidJoinConfig(
                "cte_name, join_table, and on_clause must be non-empty".to_string(),
            ));
        }
        if !scoring::select_has_limit(&self.top_k_query) {
            return Err(ValidationError::MissingJoinLimit);
        }
        let (inner_sql, values) = self.top_k_query.build(sea_query::PostgresQueryBuilder);
        let join_kw = match self.join_type {
            JoinType::Inner => "INNER JOIN",
            JoinType::Left => "LEFT JOIN",
            JoinType::Right => "RIGHT JOIN",
            JoinType::Full => "FULL OUTER JOIN",
            JoinType::Cross => "CROSS JOIN",
            JoinType::Semi | JoinType::Anti => {
                return Err(ValidationError::InvalidJoinConfig(
                    "TopKThenJoinBuilder does not accept Semi/Anti join types".to_string(),
                ));
            }
        };
        let q_cte = format!("\"{}\"", self.cte_name.replace('"', "\"\""));
        let q_tbl = format!("\"{}\"", self.join_table.replace('"', "\"\""));
        let tbl_ref = match self.join_alias {
            Some(a) => format!("{q_tbl} AS \"{}\"", a.replace('"', "\"\"")),
            None => q_tbl,
        };
        let proj = if self.select_list.is_empty() {
            "*".to_string()
        } else {
            self.select_list.join(", ")
        };
        let sql = format!(
            "WITH {q_cte} AS MATERIALIZED ({inner_sql}) SELECT {proj} FROM {q_cte} {join_kw} {tbl_ref} ON {}",
            self.on_clause
        );
        Ok((sql, values))
    }
}

/// Generates a `LEFT JOIN LATERAL unnest("<col>") AS "<alias>"("<elem>") ON TRUE`
/// clause for expanding indexed PostgreSQL array columns.
pub fn lateral_unnest_sql(
    array_column: &str,
    table_alias: &str,
    element_alias: &str,
) -> Result<String, ValidationError> {
    if array_column.trim().is_empty()
        || table_alias.trim().is_empty()
        || element_alias.trim().is_empty()
    {
        return Err(ValidationError::InvalidJoinConfig(
            "array_column, table_alias, and element_alias must be non-empty".to_string(),
        ));
    }
    let q_col = format!("\"{}\"", array_column.replace('"', "\"\""));
    let q_ta = format!("\"{}\"", table_alias.replace('"', "\"\""));
    let q_ea = format!("\"{}\"", element_alias.replace('"', "\"\""));
    Ok(format!(
        "LEFT JOIN LATERAL unnest({q_col}) AS {q_ta}({q_ea}) ON TRUE"
    ))
}

/// Helper describing a partitioned-join pair where both ParadeDB indexes
/// use `WITH (partition_by = '<equi_join_keys>')`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionedJoinSpec {
    /// Left table name.
    pub left_table: String,
    /// Right table name.
    pub right_table: String,
    /// Shared equi-join partition key columns.
    pub partition_keys: Vec<String>,
}

impl PartitionedJoinSpec {
    /// Creates a new partitioned-join specification.
    pub fn new<I, S>(
        left_table: impl Into<String>,
        right_table: impl Into<String>,
        partition_keys: I,
    ) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let keys: Vec<String> = partition_keys.into_iter().map(Into::into).collect();
        if keys.is_empty() {
            return Err(ValidationError::InvalidJoinConfig(
                "PartitionedJoinSpec requires at least one partition key".to_string(),
            ));
        }
        Ok(Self {
            left_table: left_table.into(),
            right_table: right_table.into(),
            partition_keys: keys,
        })
    }

    /// Applies `partition_by` to a [`crate::indexing::ParadeDbIndexCreateStatement`].
    #[must_use]
    pub fn apply_to_index(
        &self,
        stmt: crate::indexing::ParadeDbIndexCreateStatement,
    ) -> crate::indexing::ParadeDbIndexCreateStatement {
        let cols: Vec<sea_query::Alias> = self
            .partition_keys
            .iter()
            .map(sea_query::Alias::new)
            .collect();
        stmt.partition_by(cols)
    }
}

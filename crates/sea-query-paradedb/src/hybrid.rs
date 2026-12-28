//! Hybrid search Reciprocal Rank Fusion (RRF) CTE builder.
//!
//! Combines a BM25 lexical Top-K branch and a vector ANN Top-K branch (or additional
//! named branches) using `weight / (k + rank)` with default `k = 60`.
//!
//! # Examples
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::hybrid::{self, RrfBranch};
//! use sea_query_paradedb::search;
//!
//! let (sql, values) = hybrid::rrf()
//!     .from(Alias::new("mock_items"))
//!     .key(Alias::new("id"))
//!     .column(Alias::new("description"))
//!     .k(60)
//!     .text(
//!         RrfBranch::bm25()
//!             .match_any(Alias::new("description"), "running shoes")
//!             .tiebreak(Alias::new("id"))
//!             .limit(100)
//!             .weight(1.0),
//!     )
//!     .vector(
//!         RrfBranch::cosine(Alias::new("embedding"), vec![0.1_f32, 0.2, 0.3])
//!             .filter(Expr::col(Alias::new("id")).pdb_search(search::all()))
//!             .tiebreak(Alias::new("id"))
//!             .limit(100)
//!             .weight(0.7),
//!     )
//!     .limit(10)
//!     .build_sql()
//!     .unwrap();
//!
//! assert!(sql.contains("WITH"));
//! assert!(sql.contains("RANK() OVER"));
//! assert!(sql.contains("UNION ALL"));
//! assert!(sql.contains("pdb.score"));
//! assert!(sql.contains("<=>"));
//! assert!(!values.0.is_empty());
//! ```

use sea_query::{
    Alias, ColumnRef, CommonTableExpression, DynIden, Expr, ExprTrait, IntoColumnRef, IntoIden,
    IntoTableRef, NullOrdering, Order, PostgresQueryBuilder, Query, SelectStatement, TableRef,
    UnionType, Values, WithClause, WithQuery,
};

use crate::error::ValidationError;
use crate::expr::{IntoPdbRhs, ParadeDbExpr};
use crate::indexing::VectorMetric;
use crate::query::PdbQuery;
use crate::scoring::{self, select_has_paradedb_predicate};
use crate::search;
use crate::tokenizer::{format_f64, validate_alias};
use crate::vector::{self, IntoPdbVector, MAX_VECTOR_TIEBREAKERS, VectorRhs};

/// Default Reciprocal Rank Fusion rank constant (`k = 60`).
pub const DEFAULT_RRF_K: u32 = 60;

/// Ranking strategy of an [`RrfBranch`].
#[derive(Debug, Clone)]
pub enum RrfBranchKind {
    /// Lexical BM25 Top-K branch ordered by `pdb.score(key) DESC`.
    Bm25 {
        /// Optional override for the key column passed to `pdb.score(...)`.
        score_key: Option<ColumnRef>,
    },
    /// Vector ANN Top-K branch ordered by `<col> <op> <vec> ASC NULLS LAST`.
    Vector {
        /// Indexed vector column.
        column: ColumnRef,
        /// Distance metric (`L2`, `Cosine`, or `InnerProduct`).
        metric: VectorMetric,
        /// Query vector RHS.
        rhs: VectorRhs,
    },
}

/// A single ranked candidate branch inside [`RrfBuilder`].
#[derive(Debug, Clone)]
pub struct RrfBranch {
    kind: RrfBranchKind,
    filters: Vec<Expr>,
    tiebreakers: Vec<ColumnRef>,
    limit: Option<u64>,
    weight: f64,
}

impl RrfBranch {
    /// Starts a lexical BM25 branch (`ORDER BY pdb.score(key) DESC`).
    #[must_use]
    pub fn bm25() -> Self {
        Self {
            kind: RrfBranchKind::Bm25 { score_key: None },
            filters: Vec::new(),
            tiebreakers: Vec::new(),
            limit: None,
            weight: 1.0,
        }
    }

    /// Starts a vector branch with the given [`VectorMetric`].
    #[must_use]
    pub fn vector(
        col: impl IntoColumnRef,
        metric: VectorMetric,
        query_vec: impl IntoPdbVector,
    ) -> Self {
        Self {
            kind: RrfBranchKind::Vector {
                column: col.into_column_ref(),
                metric,
                rhs: query_vec.into_pdb_vector(),
            },
            filters: Vec::new(),
            tiebreakers: Vec::new(),
            limit: None,
            weight: 1.0,
        }
    }

    /// Starts a cosine-distance vector branch (`<=>`).
    #[must_use]
    pub fn cosine(col: impl IntoColumnRef, query_vec: impl IntoPdbVector) -> Self {
        Self::vector(col, VectorMetric::Cosine, query_vec)
    }

    /// Starts an L2-distance vector branch (`<->`).
    #[must_use]
    pub fn l2(col: impl IntoColumnRef, query_vec: impl IntoPdbVector) -> Self {
        Self::vector(col, VectorMetric::L2, query_vec)
    }

    /// Starts an inner-product vector branch (`<#>`).
    #[must_use]
    pub fn inner_product(col: impl IntoColumnRef, query_vec: impl IntoPdbVector) -> Self {
        Self::vector(col, VectorMetric::InnerProduct, query_vec)
    }

    /// Overrides the key column passed to `pdb.score(...)` on a BM25 branch.
    #[must_use]
    pub fn score_key(mut self, key: impl IntoColumnRef) -> Self {
        if let RrfBranchKind::Bm25 { score_key } = &mut self.kind {
            *score_key = Some(key.into_column_ref());
        }
        self
    }

    /// Adds a `col ||| rhs` (match any token) predicate to this branch.
    #[must_use]
    pub fn match_any(mut self, col: impl IntoColumnRef, rhs: impl IntoPdbRhs) -> Self {
        self.filters.push(Expr::col(col).pdb_match_any(rhs));
        self
    }

    /// Adds a `col &&& rhs` (match all tokens) predicate to this branch.
    #[must_use]
    pub fn match_all(mut self, col: impl IntoColumnRef, rhs: impl IntoPdbRhs) -> Self {
        self.filters.push(Expr::col(col).pdb_match_all(rhs));
        self
    }

    /// Adds a `col === rhs` (exact finalized token) predicate to this branch.
    #[must_use]
    pub fn term(mut self, col: impl IntoColumnRef, rhs: impl IntoPdbRhs) -> Self {
        self.filters.push(Expr::col(col).pdb_term(rhs));
        self
    }

    /// Adds a `col ### rhs` (ordered phrase) predicate to this branch.
    #[must_use]
    pub fn phrase(mut self, col: impl IntoColumnRef, rhs: impl IntoPdbRhs) -> Self {
        self.filters.push(Expr::col(col).pdb_phrase(rhs));
        self
    }

    /// Adds a `col @@@ query` predicate to this branch.
    #[must_use]
    pub fn search(mut self, col: impl IntoColumnRef, query: impl Into<PdbQuery>) -> Self {
        self.filters.push(Expr::col(col).pdb_search(query));
        self
    }

    /// Adds an arbitrary SQL `WHERE` predicate to this branch.
    #[must_use]
    pub fn filter(mut self, expr: Expr) -> Self {
        self.filters.push(expr);
        self
    }

    /// Appends an indexed tiebreaker column to this branch's `ORDER BY`.
    #[must_use]
    pub fn tiebreak(mut self, col: impl IntoColumnRef) -> Self {
        self.tiebreakers.push(col.into_column_ref());
        self
    }

    /// Sets the candidate `LIMIT` for this branch (recommended: 100-200 for a top-10 result).
    #[must_use]
    pub const fn limit(mut self, limit: u64) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Sets the RRF weight for this branch (must be finite and `> 0.0`, default `1.0`).
    #[must_use]
    pub const fn weight(mut self, weight: f64) -> Self {
        self.weight = weight;
        self
    }
}

/// Builder for a Reciprocal Rank Fusion (`WITH text AS (...), vector AS (...), fused AS (...)`)
/// hybrid search query.
#[derive(Debug, Clone)]
pub struct RrfBuilder {
    table: Option<TableRef>,
    key: Option<DynIden>,
    columns: Vec<DynIden>,
    score_alias: String,
    shared_filters: Vec<Expr>,
    k: u32,
    branches: Vec<(String, RrfBranch)>,
    limit: Option<u64>,
    offset: Option<u64>,
}

impl Default for RrfBuilder {
    fn default() -> Self {
        Self {
            table: None,
            key: None,
            columns: Vec::new(),
            score_alias: "score".to_owned(),
            shared_filters: Vec::new(),
            k: DEFAULT_RRF_K,
            branches: Vec::new(),
            limit: None,
            offset: None,
        }
    }
}

/// Starts a new [`RrfBuilder`] with default rank constant `k = 60`.
#[must_use]
pub fn rrf() -> RrfBuilder {
    RrfBuilder::default()
}

impl RrfBuilder {
    /// Sets the target table searched by every branch and joined back in the final `SELECT`.
    #[must_use]
    pub fn from(mut self, table: impl IntoTableRef) -> Self {
        self.table = Some(table.into_table_ref());
        self
    }

    /// Sets the unique key column used for `USING (key)` and `GROUP BY key`.
    #[must_use]
    pub fn key(mut self, key: impl IntoIden) -> Self {
        self.key = Some(key.into_iden());
        self
    }

    /// Adds a column from the target table to the final `SELECT` list.
    #[must_use]
    pub fn column(mut self, col: impl IntoIden) -> Self {
        self.columns.push(col.into_iden());
        self
    }

    /// Adds multiple columns from the target table to the final `SELECT` list.
    #[must_use]
    pub fn columns<I, C>(mut self, cols: I) -> Self
    where
        I: IntoIterator<Item = C>,
        C: IntoIden,
    {
        self.columns
            .extend(cols.into_iter().map(IntoIden::into_iden));
        self
    }

    /// Sets the alias for the fused RRF score column (default `"score"`).
    #[must_use]
    pub fn score_alias(mut self, alias: impl Into<String>) -> Self {
        self.score_alias = alias.into();
        self
    }

    /// Adds a shared eligibility filter applied to every branch.
    #[must_use]
    pub fn shared_filter(mut self, expr: Expr) -> Self {
        self.shared_filters.push(expr);
        self
    }

    /// Sets the RRF rank constant `k` (must be `>= 1`, default `60`).
    #[must_use]
    pub const fn k(mut self, k: u32) -> Self {
        self.k = k;
        self
    }

    /// Adds the lexical BM25 branch under CTE name `"text"`.
    #[must_use]
    pub fn text(self, branch: RrfBranch) -> Self {
        self.branch("text", branch)
    }

    /// Adds the vector ANN branch under CTE name `"vector"`.
    #[must_use]
    pub fn vector(self, branch: RrfBranch) -> Self {
        self.branch("vector", branch)
    }

    /// Adds a custom-named branch CTE to the fusion.
    #[must_use]
    pub fn branch(mut self, name: impl Into<String>, branch: RrfBranch) -> Self {
        self.branches.push((name.into(), branch));
        self
    }

    /// Sets the final result `LIMIT` (required, must be `>= 1`).
    #[must_use]
    pub const fn limit(mut self, limit: u64) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Sets an optional final `OFFSET`.
    #[must_use]
    pub const fn offset(mut self, offset: u64) -> Self {
        self.offset = Some(offset);
        self
    }

    /// Validates all RRF inputs and builds the SeaQuery [`WithQuery`].
    pub fn build(self) -> Result<WithQuery, ValidationError> {
        if self.k == 0 {
            return Err(ValidationError::InvalidRrfConfig(
                "RRF constant k must be >= 1".into(),
            ));
        }
        validate_alias(&self.score_alias)?;
        let table = self.table.ok_or_else(|| {
            ValidationError::InvalidRrfConfig("RRF requires a target table (.from(...))".into())
        })?;
        let key = self.key.ok_or_else(|| {
            ValidationError::InvalidRrfConfig("RRF requires a unique key column (.key(...))".into())
        })?;
        let final_limit = match self.limit {
            Some(l) if l > 0 => l,
            _ => {
                return Err(ValidationError::InvalidRrfConfig(
                    "RRF requires a final LIMIT >= 1".into(),
                ));
            }
        };
        if self.branches.len() < 2 {
            return Err(ValidationError::InvalidRrfConfig(
                "RRF requires at least two branches (e.g. .text(...) and .vector(...))".into(),
            ));
        }

        let mut with_clause = WithClause::new();
        let mut seen_names: Vec<String> = Vec::with_capacity(self.branches.len());
        let mut union_select: Option<SelectStatement> = None;
        let mut prior_params: usize = 0;

        for (name, branch) in self.branches {
            validate_alias(&name)?;
            if name == "fused" || seen_names.iter().any(|n| n == &name) {
                return Err(ValidationError::InvalidRrfConfig(format!(
                    "duplicate or reserved RRF branch CTE name {name:?}"
                )));
            }
            seen_names.push(name.clone());

            if !branch.weight.is_finite() || branch.weight <= 0.0 {
                return Err(ValidationError::InvalidRrfConfig(format!(
                    "branch {name:?} weight {} must be finite and > 0.0",
                    branch.weight
                )));
            }
            let branch_limit = match branch.limit {
                Some(l) if l > 0 => l,
                _ => {
                    return Err(ValidationError::InvalidRrfConfig(format!(
                        "branch {name:?} requires a candidate LIMIT >= 1"
                    )));
                }
            };

            let mut branch_select = Query::select();
            branch_select.column(key.clone()).from(table.clone());
            for f in &self.shared_filters {
                branch_select.and_where(f.clone());
            }
            for f in branch.filters {
                branch_select.and_where(f);
            }

            let tiebreakers = if branch.tiebreakers.is_empty() {
                vec![ColumnRef::Column(key.clone().into())]
            } else {
                branch.tiebreakers
            };

            match branch.kind {
                RrfBranchKind::Bm25 { score_key } => {
                    if !select_has_paradedb_predicate(&branch_select) {
                        return Err(ValidationError::InvalidRrfConfig(format!(
                            "BM25 branch {name:?} requires a ParadeDB search predicate"
                        )));
                    }
                    let sk = score_key.unwrap_or_else(|| ColumnRef::Column(key.clone().into()));
                    let score_expr = scoring::score(sk);
                    let rank_expr = build_rank_over_expr(score_expr.clone(), "DESC", &tiebreakers);
                    branch_select.expr_as(rank_expr, Alias::new("rank"));
                    branch_select.order_by_expr(score_expr, Order::Desc);
                    for tb in tiebreakers {
                        branch_select.order_by(tb, Order::Asc);
                    }
                }
                RrfBranchKind::Vector {
                    column,
                    metric,
                    rhs,
                } => {
                    if tiebreakers.len() > MAX_VECTOR_TIEBREAKERS {
                        return Err(ValidationError::TooManyVectorTiebreakers {
                            count: tiebreakers.len(),
                            max: MAX_VECTOR_TIEBREAKERS,
                        });
                    }
                    if !select_has_paradedb_predicate(&branch_select) {
                        branch_select.and_where(Expr::col(key.clone()).pdb_search(search::all()));
                    }
                    vector::validate_no_where_vector_distance(&branch_select)?;
                    let rhs_expr = rhs.try_into_expr()?;
                    let rhs_reuse = reuse_rhs_placeholders(&rhs_expr, prior_params);
                    let rank_dist_expr = vector::distance_expr(
                        Expr::col(column.clone()),
                        metric,
                        vector::expr_rhs(rhs_expr),
                    )?;
                    let order_dist_expr = vector::distance_expr(
                        Expr::col(column),
                        metric,
                        vector::expr_rhs(rhs_reuse),
                    )?;
                    let rank_expr =
                        build_rank_over_expr(rank_dist_expr, "ASC NULLS LAST", &tiebreakers);
                    branch_select.expr_as(rank_expr, Alias::new("rank"));
                    branch_select.order_by_expr_with_nulls(
                        order_dist_expr,
                        Order::Asc,
                        NullOrdering::Last,
                    );
                    for tb in tiebreakers {
                        branch_select.order_by(tb, Order::Asc);
                    }
                }
            }

            branch_select.limit(branch_limit);
            prior_params += branch_select.build(PostgresQueryBuilder).1.0.len();

            let mut cte = CommonTableExpression::new();
            cte.query(branch_select).table_name(Alias::new(&name));
            with_clause.cte(cte);

            let w = format_rrf_weight(branch.weight);
            let k = self.k;
            let mut part = Query::select();
            part.column(key.clone())
                .expr_as(
                    Expr::cust(format!("{w} / ({k} + \"rank\")")),
                    Alias::new("weight"),
                )
                .from(Alias::new(&name));

            union_select = Some(match union_select {
                None => part,
                Some(mut acc) => {
                    acc.union(UnionType::All, part);
                    acc
                }
            });
        }

        let score_alias = Alias::new(&self.score_alias);
        let mut fused_select = Query::select();
        fused_select
            .column(key.clone())
            .expr_as(Expr::cust("SUM(\"weight\")::float8"), score_alias.clone())
            .from_subquery(union_select.expect("at least 2 branches"), Alias::new("u"))
            .group_by_col(key.clone());

        let mut fused_cte = CommonTableExpression::new();
        fused_cte
            .query(fused_select)
            .table_name(Alias::new("fused"));
        with_clause.cte(fused_cte);

        let mut main = Query::select();
        let m_alias = Alias::new("m");
        let f_alias = Alias::new("f");
        main.column((m_alias.clone(), key.clone()));
        for col in &self.columns {
            if col.to_string() != key.to_string() {
                main.column((m_alias.clone(), col.clone()));
            }
        }
        main.column((f_alias.clone(), score_alias.clone()))
            .from_as(Alias::new("fused"), f_alias.clone())
            .inner_join(
                table.alias(m_alias.clone()),
                Expr::col((f_alias.clone(), key.clone())).equals((m_alias.clone(), key.clone())),
            )
            .order_by((f_alias, score_alias), Order::Desc)
            .order_by((m_alias, key), Order::Asc)
            .limit(final_limit);
        if let Some(offset) = self.offset {
            main.offset(offset);
        }

        Ok(main.with(with_clause))
    }

    /// Builds and renders PostgreSQL SQL and bound parameter values.
    pub fn build_sql(self) -> Result<(String, Values), ValidationError> {
        let query = self.build()?;
        Ok(query.build(PostgresQueryBuilder))
    }
}

/// Formats a positive finite RRF branch weight as a PostgreSQL numeric literal
/// (always including a decimal point when whole, e.g. `1.0`) so PostgreSQL never
/// performs integer division in `weight / (k + "rank")`.
fn format_rrf_weight(weight: f64) -> String {
    let mut s = format_f64(weight);
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    s
}

fn build_rank_over_expr(primary: Expr, dir: &str, tiebreakers: &[ColumnRef]) -> Expr {
    let mut exprs = Vec::with_capacity(1 + tiebreakers.len());
    exprs.push(primary);
    let mut order_parts = vec![format!("$1 {dir}")];
    for tb in tiebreakers {
        exprs.push(Expr::col(tb.clone()));
        order_parts.push(format!("${} ASC", exprs.len()));
    }
    Expr::cust_with_exprs(
        format!("RANK() OVER (ORDER BY {})", order_parts.join(", ")),
        exprs,
    )
}

/// Returns a SeaQuery expression that reuses the exact PostgreSQL `$N` parameter
/// placeholders already bound by `rhs_expr` in the `SELECT` list (starting at
/// `prior_params + 1`) so the vector query parameter is bound once and reused in both
/// `RANK() OVER (ORDER BY ...)` and `ORDER BY ...`, preserving ParadeDB's
/// `TopKScanExecState` on the vector branch.
fn reuse_rhs_placeholders(rhs_expr: &Expr, prior_params: usize) -> Expr {
    let (rendered_sql, rendered_vals) = Query::select()
        .expr(rhs_expr.clone())
        .build(PostgresQueryBuilder);
    if rendered_vals.0.is_empty() {
        return rhs_expr.clone();
    }
    let expr_sql = rendered_sql
        .strip_prefix("SELECT ")
        .unwrap_or(&rendered_sql);
    Expr::cust(shift_pg_placeholders(expr_sql, prior_params))
}

/// Shifts PostgreSQL positional parameter placeholders (`$1`, `$2`, ...) in `sql`
/// by `offset`, ignoring placeholders inside single- or double-quoted SQL literals.
fn shift_pg_placeholders(sql: &str, offset: usize) -> String {
    if offset == 0 {
        return sql.to_owned();
    }
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len() + 8);
    let mut i = 0;
    let mut in_single = false;
    let mut in_double = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_single {
            out.push(b as char);
            if b == b'\'' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    out.push('\'');
                    i += 2;
                    continue;
                }
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            out.push(b as char);
            if b == b'"' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                    out.push('"');
                    i += 2;
                    continue;
                }
                in_double = false;
            }
            i += 1;
            continue;
        }
        if b == b'\'' {
            in_single = true;
            out.push('\'');
            i += 1;
            continue;
        }
        if b == b'"' {
            in_double = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'$' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if let Ok(idx) = sql[i + 1..j].parse::<usize>() {
                out.push('$');
                out.push_str(&(idx + offset).to_string());
                i = j;
                continue;
            }
        }
        out.push(b as char);
        i += 1;
    }
    out
}

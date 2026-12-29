//! ParadeDB BM25 scoring, score explanation, highlighting snippets, and Select validation helpers.
//!
//! # BM25 scores and row visibility
//!
//! ParadeDB computes BM25 statistics (document frequency, average field length) over **every
//! indexed row**, including rows hidden from the current role by PostgreSQL Row-Level Security
//! (RLS) or application-level tenant filters. Dead tuples also remain in those statistics until
//! `VACUUM` cleans them up.
//!
//! Because a BM25 score can reflect corpus statistics from rows the caller is not allowed to
//! read, return `pdb.score` only when the index is private to that caller, keep restricted rows
//! in a separate table and index, or omit scores from restricted API responses.
//!
//! ```
//! use sea_query::{Alias, Order, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::scoring::{self, SnippetOptions};
//!
//! let snippet = scoring::snippet("description", SnippetOptions::default().max_num_chars(80)).unwrap();
//! let (sql, _) = Query::select()
//!     .column(Alias::new("id"))
//!     .expr_as(scoring::score("id"), Alias::new("score"))
//!     .expr_as(snippet, Alias::new("snippet"))
//!     .from(Alias::new("mock_items"))
//!     .order_by_expr(scoring::score("id"), Order::Desc)
//!     .limit(10)
//!     .build(PostgresQueryBuilder);
//! assert!(sql.contains("pdb.score"));
//! assert!(sql.contains("pdb.snippet"));
//! ```

use sea_query::{Expr, IntoColumnRef, PostgresQueryBuilder, SelectStatement, Value};

use crate::error::ValidationError;
use crate::tokenizer::validate_alias;

/// ParadeDB BM25 relevance score function (`pdb.score`).
pub const FN_SCORE: &str = "pdb.score";
/// ParadeDB BM25 score explanation function (`pdb.explain_score`).
pub const FN_EXPLAIN_SCORE: &str = "pdb.explain_score";
/// ParadeDB single-best snippet highlighting function (`pdb.snippet`).
pub const FN_SNIPPET: &str = "pdb.snippet";
/// ParadeDB multi-snippet highlighting function (`pdb.snippets`).
pub const FN_SNIPPETS: &str = "pdb.snippets";
/// ParadeDB snippet byte-offset function (`pdb.snippet_positions`).
pub const FN_SNIPPET_POSITIONS: &str = "pdb.snippet_positions";

/// Emits `pdb.score(col)`, returning the BM25 relevance score (`float4`) for a matched row.
///
/// Requires a ParadeDB search operator on the same table (or `key @@@ pdb.all()`).
///
/// # BM25 score visibility
///
/// ParadeDB computes BM25 statistics across all indexed rows, including rows hidden by
/// Row-Level Security or application filters, and dead rows until `VACUUM`. Return scores
/// only when exposing whole-index corpus statistics is acceptable for the caller.
///
/// ```
/// use sea_query::{Expr, Iden, PostgresQueryBuilder, Query};
/// use sea_query_paradedb::expr::ParadeDbExpr;
/// use sea_query_paradedb::search;
///
/// #[derive(Iden)]
/// enum MockItems { Table, Id, Description }
///
/// let (sql, _) = Query::select()
///     .column(MockItems::Id)
///     .expr_as(search::score(MockItems::Id), "score")
///     .from(MockItems::Table)
///     .and_where(Expr::col(MockItems::Description).pdb_match_any("shoes"))
///     .limit(10)
///     .build(PostgresQueryBuilder);
/// assert!(sql.contains(r#"pdb.score("id") AS "score""#));
/// ```
#[must_use]
pub fn score(col: impl IntoColumnRef) -> Expr {
    score_expr(Expr::col(col))
}

/// Emits `pdb.score(expr)` for an arbitrary column or expression.
#[must_use]
pub fn score_expr(expr: Expr) -> Expr {
    Expr::cust_with_exprs(format!("{FN_SCORE}($1)"), [expr])
}

/// Emits `pdb.explain_score(col)`, returning a `jsonb` breakdown of the BM25 score.
///
/// # Notes
///
/// - Valid only in the `SELECT` list (not in `WHERE`).
/// - Requires a ParadeDB search operator on the same table.
/// - Re-reads row terms and costs more than `pdb.score`; pair with a small `LIMIT`.
/// - Intended for query tuning: its JSON keys and wording may change across `pg_search` releases.
#[must_use]
pub fn explain_score(col: impl IntoColumnRef) -> Expr {
    explain_score_expr(Expr::col(col))
}

/// Emits `pdb.explain_score(expr)` for an arbitrary column or expression.
#[must_use]
pub fn explain_score_expr(expr: Expr) -> Expr {
    Expr::cust_with_exprs(format!("{FN_EXPLAIN_SCORE}($1)"), [expr])
}

/// Sort order for multi-snippet results from `pdb.snippets`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SnippetSortBy {
    /// Sort snippets by descending relevance score (ParadeDB default).
    #[default]
    Score,
    /// Sort snippets by their byte position in the source document.
    Position,
}

impl SnippetSortBy {
    /// Returns the ParadeDB SQL literal for this sort mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Score => "score",
            Self::Position => "position",
        }
    }
}

/// Options for `pdb.snippet(field, ...)`.
///
/// `start_tag` and `end_tag` are always bound as query parameters (`$1`, `$2`).
/// `"limit"` and `"offset"` are always quoted as PostgreSQL identifiers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnippetOptions {
    /// Leading highlight tag (ParadeDB default `<b>`). Bound as a SQL parameter.
    pub start_tag: Option<String>,
    /// Trailing highlight tag (ParadeDB default `</b>`). Bound as a SQL parameter.
    pub end_tag: Option<String>,
    /// Maximum characters in the snippet (ParadeDB default `150`).
    pub max_num_chars: Option<u32>,
    /// Maximum number of fragments/matches (`"limit" => ...`).
    pub limit: Option<u32>,
    /// Offset into fragments/matches (`"offset" => ...`).
    pub offset: Option<u32>,
}

impl SnippetOptions {
    /// Sets `start_tag => $param`.
    #[must_use]
    pub fn start_tag(mut self, tag: impl Into<String>) -> Self {
        self.start_tag = Some(tag.into());
        self
    }

    /// Sets `end_tag => $param`.
    #[must_use]
    pub fn end_tag(mut self, tag: impl Into<String>) -> Self {
        self.end_tag = Some(tag.into());
        self
    }

    /// Sets `max_num_chars => n` (must be `>= 1` and fit in PostgreSQL `int4`).
    #[must_use]
    pub const fn max_num_chars(mut self, max_num_chars: u32) -> Self {
        self.max_num_chars = Some(max_num_chars);
        self
    }

    /// Sets `"limit" => n` (must be `>= 1` and fit in PostgreSQL `int4`).
    #[must_use]
    pub const fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Sets `"offset" => n` (must fit in PostgreSQL `int4`).
    #[must_use]
    pub const fn offset(mut self, offset: u32) -> Self {
        self.offset = Some(offset);
        self
    }

    /// Validates all configured snippet options.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_positive_i32("max_num_chars", self.max_num_chars)?;
        validate_positive_i32("limit", self.limit)?;
        validate_non_negative_i32("offset", self.offset)?;
        Ok(())
    }
}

/// Options for `pdb.snippets(field, ...)`.
///
/// `start_tag` and `end_tag` are bound as query parameters. `"limit"` and `"offset"`
/// are quoted. `sort_by` renders as an allowlisted SQL literal (`'score'` or `'position'`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SnippetsOptions {
    /// Leading highlight tag (ParadeDB default `<b>`). Bound as a SQL parameter.
    pub start_tag: Option<String>,
    /// Trailing highlight tag (ParadeDB default `</b>`). Bound as a SQL parameter.
    pub end_tag: Option<String>,
    /// Maximum characters per snippet (ParadeDB default `150`).
    pub max_num_chars: Option<u32>,
    /// Maximum number of snippets to return (`"limit" => ...`, ParadeDB default `5`).
    pub limit: Option<u32>,
    /// Number of snippets to skip (`"offset" => ...`, ParadeDB default `0`).
    pub offset: Option<u32>,
    /// Ordering of returned snippets (`sort_by => 'score' | 'position'`).
    pub sort_by: Option<SnippetSortBy>,
}

impl SnippetsOptions {
    /// Sets `start_tag => $param`.
    #[must_use]
    pub fn start_tag(mut self, tag: impl Into<String>) -> Self {
        self.start_tag = Some(tag.into());
        self
    }

    /// Sets `end_tag => $param`.
    #[must_use]
    pub fn end_tag(mut self, tag: impl Into<String>) -> Self {
        self.end_tag = Some(tag.into());
        self
    }

    /// Sets `max_num_chars => n` (must be `>= 1` and fit in PostgreSQL `int4`).
    #[must_use]
    pub const fn max_num_chars(mut self, max_num_chars: u32) -> Self {
        self.max_num_chars = Some(max_num_chars);
        self
    }

    /// Sets `"limit" => n` (must be `>= 1` and fit in PostgreSQL `int4`).
    #[must_use]
    pub const fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Sets `"offset" => n` (must fit in PostgreSQL `int4`).
    #[must_use]
    pub const fn offset(mut self, offset: u32) -> Self {
        self.offset = Some(offset);
        self
    }

    /// Sets `sort_by => 'score'` or `sort_by => 'position'`.
    #[must_use]
    pub const fn sort_by(mut self, sort_by: SnippetSortBy) -> Self {
        self.sort_by = Some(sort_by);
        self
    }

    /// Validates all configured snippets options.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_positive_i32("max_num_chars", self.max_num_chars)?;
        validate_positive_i32("limit", self.limit)?;
        validate_non_negative_i32("offset", self.offset)?;
        Ok(())
    }
}

/// Options for `pdb.snippet_positions(field, ...)`.
///
/// `"limit"` and `"offset"` are always quoted as PostgreSQL identifiers.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SnippetPositionsOptions {
    /// Maximum number of byte-offset pairs (`"limit" => ...`).
    pub limit: Option<u32>,
    /// Number of byte-offset pairs to skip (`"offset" => ...`).
    pub offset: Option<u32>,
}

impl SnippetPositionsOptions {
    /// Sets `"limit" => n` (must be `>= 1` and fit in PostgreSQL `int4`).
    #[must_use]
    pub const fn limit(mut self, limit: u32) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Sets `"offset" => n` (must fit in PostgreSQL `int4`).
    #[must_use]
    pub const fn offset(mut self, offset: u32) -> Self {
        self.offset = Some(offset);
        self
    }

    /// Validates all configured snippet-position options.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_positive_i32("limit", self.limit)?;
        validate_non_negative_i32("offset", self.offset)?;
        Ok(())
    }
}

/// Emits `pdb.snippet(col, ...)` returning the single best highlighted snippet (`text`).
///
/// Highlighting is expensive and unsupported for fuzzy queries; pair with a query `LIMIT`.
pub fn snippet(col: impl IntoColumnRef, opts: SnippetOptions) -> Result<Expr, ValidationError> {
    snippet_expr(Expr::col(col), opts)
}

/// Emits `pdb.snippet(expr, ...)` for an arbitrary column or aliased expression.
pub fn snippet_expr(expr: Expr, opts: SnippetOptions) -> Result<Expr, ValidationError> {
    opts.validate()?;
    let mut parts = vec!["$1".to_owned()];
    let mut exprs = vec![expr];

    if let Some(tag) = opts.start_tag {
        exprs.push(Expr::val(tag));
        parts.push(format!("start_tag => ${}", exprs.len()));
    }
    if let Some(tag) = opts.end_tag {
        exprs.push(Expr::val(tag));
        parts.push(format!("end_tag => ${}", exprs.len()));
    }
    if let Some(max_chars) = opts.max_num_chars {
        parts.push(format!("max_num_chars => {max_chars}"));
    }
    if let Some(limit) = opts.limit {
        parts.push(format!(r#""limit" => {limit}"#));
    }
    if let Some(offset) = opts.offset {
        parts.push(format!(r#""offset" => {offset}"#));
    }

    Ok(Expr::cust_with_exprs(
        format!("{FN_SNIPPET}({})", parts.join(", ")),
        exprs,
    ))
}

/// Emits `pdb.snippets(col, ...)` returning an array of highlighted snippets (`text[]`).
///
/// Highlighting is expensive and unsupported for fuzzy queries; pair with a query `LIMIT`.
pub fn snippets(col: impl IntoColumnRef, opts: SnippetsOptions) -> Result<Expr, ValidationError> {
    snippets_expr(Expr::col(col), opts)
}

/// Emits `pdb.snippets(expr, ...)` for an arbitrary column or aliased expression.
pub fn snippets_expr(expr: Expr, opts: SnippetsOptions) -> Result<Expr, ValidationError> {
    opts.validate()?;
    let mut parts = vec!["$1".to_owned()];
    let mut exprs = vec![expr];

    if let Some(tag) = opts.start_tag {
        exprs.push(Expr::val(tag));
        parts.push(format!("start_tag => ${}", exprs.len()));
    }
    if let Some(tag) = opts.end_tag {
        exprs.push(Expr::val(tag));
        parts.push(format!("end_tag => ${}", exprs.len()));
    }
    if let Some(max_chars) = opts.max_num_chars {
        parts.push(format!("max_num_chars => {max_chars}"));
    }
    if let Some(limit) = opts.limit {
        parts.push(format!(r#""limit" => {limit}"#));
    }
    if let Some(offset) = opts.offset {
        parts.push(format!(r#""offset" => {offset}"#));
    }
    if let Some(sort_by) = opts.sort_by {
        parts.push(format!("sort_by => '{}'", sort_by.as_str()));
    }

    Ok(Expr::cust_with_exprs(
        format!("{FN_SNIPPETS}({})", parts.join(", ")),
        exprs,
    ))
}

/// Emits `pdb.snippet_positions(col, ...)` returning byte-offset ranges (`int4[]` / `[start, end)`).
///
/// Highlighting is expensive and unsupported for fuzzy queries; pair with a query `LIMIT`.
pub fn snippet_positions(
    col: impl IntoColumnRef,
    opts: SnippetPositionsOptions,
) -> Result<Expr, ValidationError> {
    snippet_positions_expr(Expr::col(col), opts)
}

/// Emits `pdb.snippet_positions(expr, ...)` for an arbitrary column or aliased expression.
pub fn snippet_positions_expr(
    expr: Expr,
    opts: SnippetPositionsOptions,
) -> Result<Expr, ValidationError> {
    opts.validate()?;
    let mut parts = vec!["$1".to_owned()];
    if let Some(limit) = opts.limit {
        parts.push(format!(r#""limit" => {limit}"#));
    }
    if let Some(offset) = opts.offset {
        parts.push(format!(r#""offset" => {offset}"#));
    }

    Ok(Expr::cust_with_exprs(
        format!("{FN_SNIPPET_POSITIONS}({})", parts.join(", ")),
        [expr],
    ))
}

/// Emits `to_jsonb(pdb.snippet_positions(...))` so drivers can decode the 2-D `int[]`
/// payload as JSON (`[[start, end), ...]`).
pub fn snippet_positions_json_expr(
    expr: Expr,
    opts: SnippetPositionsOptions,
) -> Result<Expr, ValidationError> {
    let inner = snippet_positions_expr(expr, opts)?;
    Ok(Expr::cust_with_exprs("to_jsonb($1)", [inner]))
}

/// Validates a result-column alias used by score or snippet projections.
pub fn validate_result_alias(alias: &str) -> Result<(), ValidationError> {
    validate_alias(alias)
}

/// Emits `pdb.snippet(...)` after validating that `select` can highlight.
pub fn snippet_for_select(
    select: &SelectStatement,
    col: impl IntoColumnRef,
    opts: SnippetOptions,
) -> Result<Expr, ValidationError> {
    validate_select_for_snippet(select)?;
    snippet(col, opts)
}

/// Emits `pdb.snippets(...)` after validating that `select` can highlight.
pub fn snippets_for_select(
    select: &SelectStatement,
    col: impl IntoColumnRef,
    opts: SnippetsOptions,
) -> Result<Expr, ValidationError> {
    validate_select_for_snippet(select)?;
    snippets(col, opts)
}

/// Emits `pdb.snippet_positions(...)` after validating that `select` can highlight.
pub fn snippet_positions_for_select(
    select: &SelectStatement,
    col: impl IntoColumnRef,
    opts: SnippetPositionsOptions,
) -> Result<Expr, ValidationError> {
    validate_select_for_snippet(select)?;
    snippet_positions(col, opts)
}

/// Decodes `to_jsonb(pdb.snippet_positions(...))` into `[start, end)` byte-offset pairs.
pub fn decode_snippet_positions(
    value: &serde_json::Value,
) -> Result<Vec<(i32, i32)>, ValidationError> {
    let rows = value.as_array().ok_or_else(|| {
        ValidationError::InvalidSnippetPositions(
            "expected a JSON array of [start, end) pairs".into(),
        )
    })?;
    let mut out = Vec::with_capacity(rows.len());
    for (idx, row) in rows.iter().enumerate() {
        let pair = row.as_array().ok_or_else(|| {
            ValidationError::InvalidSnippetPositions(format!("pair {idx} is not a JSON array"))
        })?;
        if pair.len() != 2 {
            return Err(ValidationError::InvalidSnippetPositions(format!(
                "pair {idx} must contain exactly two integers, got {}",
                pair.len()
            )));
        }
        let start = json_i32(&pair[0]).ok_or_else(|| {
            ValidationError::InvalidSnippetPositions(format!("pair {idx} start is not an i32"))
        })?;
        let end = json_i32(&pair[1]).ok_or_else(|| {
            ValidationError::InvalidSnippetPositions(format!("pair {idx} end is not an i32"))
        })?;
        if start < 0 || end < start {
            return Err(ValidationError::InvalidSnippetPositions(format!(
                "pair {idx} has invalid range [{start}, {end})"
            )));
        }
        out.push((start, end));
    }
    Ok(out)
}

fn json_i32(value: &serde_json::Value) -> Option<i32> {
    value
        .as_i64()
        .and_then(|n| i32::try_from(n).ok())
        .or_else(|| value.as_u64().and_then(|n| i32::try_from(n).ok()))
}

/// Returns `true` if the rendered PostgreSQL `SELECT` contains any ParadeDB search operator
/// (`@@@`, `|||`, `&&&`, `===`, `###`, `##`, or `##>`).
#[must_use]
pub fn select_has_paradedb_predicate(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_paradedb_predicate(&sql)
}

/// Returns `true` if the rendered PostgreSQL `SELECT` contains a fuzzy query construct
/// (`::pdb.fuzzy(`, `pdb.fuzzy_term(`, `pdb.match(... distance => ...)`, or a `pdb.parse`
/// query string that uses Lucene fuzzy syntax such as `shoes~2`).
#[must_use]
pub fn select_has_fuzzy(select: &SelectStatement) -> bool {
    let (sql, values) = select.build(PostgresQueryBuilder);
    sql_has_fuzzy(&sql, &values.0)
}

/// Returns `true` if the rendered PostgreSQL `SELECT` calls `pdb.snippet`, `pdb.snippets`,
/// or `pdb.snippet_positions`.
#[must_use]
pub fn select_has_snippet(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_snippet(&sql)
}

/// Returns `true` if the rendered PostgreSQL `SELECT` calls `pdb.score` or `pdb.explain_score`.
#[must_use]
pub fn select_has_score(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_score(&sql)
}

/// Returns `true` if the rendered PostgreSQL `SELECT` has a top-level bounded `LIMIT` clause
/// (ignoring `LIMIT` clauses inside parenthesized subqueries and `LIMIT ALL`).
#[must_use]
pub fn select_has_limit(select: &SelectStatement) -> bool {
    let (sql, _) = select.build(PostgresQueryBuilder);
    sql_has_top_level_limit(&sql)
}

/// Validates that a `SelectStatement` is eligible to attach `pdb.score` or `pdb.explain_score`.
pub fn validate_select_for_score(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, _) = select.build(PostgresQueryBuilder);
    crate::vector::validate_sql_no_score_and_vector(&sql)?;
    if !sql_has_paradedb_predicate(&sql) {
        return Err(ValidationError::MissingParadeDbPredicate {
            context: "pdb.score / pdb.explain_score",
        });
    }
    Ok(())
}

/// Validates that a `SelectStatement` is eligible to attach a ParadeDB highlighting expression:
///
/// - Rejects queries containing fuzzy search constructs (`ValidationError::FuzzyHighlightingUnsupported`).
/// - Requires a ParadeDB search operator on the query (`ValidationError::MissingParadeDbPredicate`).
pub fn validate_select_for_snippet(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, values) = select.build(PostgresQueryBuilder);
    if sql_has_fuzzy(&sql, &values.0) {
        return Err(ValidationError::FuzzyHighlightingUnsupported);
    }
    if !sql_has_paradedb_predicate(&sql) {
        return Err(ValidationError::MissingParadeDbPredicate {
            context: "snippets",
        });
    }
    Ok(())
}

/// Validates that a `SelectStatement` satisfies ParadeDB `LIMIT`, predicate, and highlighting rules:
///
/// - Rejects snippet + fuzzy search combinations (`ValidationError::FuzzyHighlightingUnsupported`).
/// - Rejects snippet or score queries missing a ParadeDB operator (`ValidationError::MissingParadeDbPredicate`).
/// - Requires a top-level bounded `LIMIT` when the query uses snippets or `pdb.score` /
///   `pdb.explain_score` (`ValidationError::MissingLimit`). Selecting a score without
///   `ORDER BY pdb.score(...)` still requires `LIMIT` so scored queries stay bounded.
pub fn validate_select_limit(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, values) = select.build(PostgresQueryBuilder);
    let has_snippet = sql_has_snippet(&sql);
    let has_score = sql_has_score(&sql);
    let has_fuzzy = sql_has_fuzzy(&sql, &values.0);
    let has_pred = sql_has_paradedb_predicate(&sql);

    if has_snippet && has_fuzzy {
        return Err(ValidationError::FuzzyHighlightingUnsupported);
    }
    if has_snippet && !has_pred {
        return Err(ValidationError::MissingParadeDbPredicate {
            context: "snippets",
        });
    }
    if has_score && !has_pred {
        return Err(ValidationError::MissingParadeDbPredicate {
            context: "pdb.score / pdb.explain_score",
        });
    }
    if crate::agg::sql_has_pdb_agg(&sql) && !has_pred {
        return Err(ValidationError::MissingParadeDbPredicate {
            context: "pdb.agg / window facets",
        });
    }
    crate::agg::validate_sql_agg_visibility(&sql)?;
    crate::vector::validate_sql_vector_order(&sql)?;
    let has_vector = crate::vector::sql_has_vector_distance(&sql);
    let has_limit = sql_has_top_level_limit(&sql);
    if has_vector && !has_limit {
        return Err(ValidationError::MissingVectorLimit);
    }
    if has_pred && !has_score && !has_vector && has_limit {
        let order_keys = crate::vector::sql_order_by_key_count(&sql);
        if order_keys > 0 {
            crate::vector::validate_field_top_k_keys(order_keys)?;
        }
    }
    if (has_snippet || has_score) && !sql_has_top_level_limit(&sql) {
        let context = if has_snippet {
            "snippets"
        } else {
            "score Top-K"
        };
        return Err(ValidationError::MissingLimit { context });
    }
    Ok(())
}

fn validate_positive_i32(option: &'static str, value: Option<u32>) -> Result<(), ValidationError> {
    if let Some(v) = value {
        if v == 0 {
            return Err(ValidationError::InvalidSnippetOption {
                option,
                reason: "must be >= 1",
            });
        }
        if i32::try_from(v).is_err() {
            return Err(ValidationError::InvalidSnippetOption {
                option,
                reason: "exceeds PostgreSQL int4 maximum (2147483647)",
            });
        }
    }
    Ok(())
}

fn validate_non_negative_i32(
    option: &'static str,
    value: Option<u32>,
) -> Result<(), ValidationError> {
    if let Some(v) = value
        && i32::try_from(v).is_err()
    {
        return Err(ValidationError::InvalidSnippetOption {
            option,
            reason: "exceeds PostgreSQL int4 maximum (2147483647)",
        });
    }
    Ok(())
}

fn strip_quoted_spans(sql: &str) -> String {
    let bytes = sql.as_bytes();
    let mut out = String::with_capacity(sql.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next) = skip_sql_comment(sql, i) {
            out.extend(std::iter::repeat_n(' ', next - i));
            i = next;
            continue;
        }
        let b = bytes[i];
        if b == b'\'' || b == b'"' {
            let next = skip_sql_quote(sql, i);
            out.extend(std::iter::repeat_n(' ', next - i));
            i = next;
            continue;
        }
        let ch = sql[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn skip_sql_comment(sql: &str, i: usize) -> Option<usize> {
    let bytes = sql.as_bytes();
    if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
        let mut j = i + 2;
        while j < bytes.len() && bytes[j] != b'\n' {
            j += 1;
        }
        return Some(j);
    }
    if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
        let mut j = i + 2;
        while j + 1 < bytes.len() && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
            j += 1;
        }
        return Some((j + 2).min(bytes.len()));
    }
    None
}

fn skip_sql_quote(sql: &str, i: usize) -> usize {
    let bytes = sql.as_bytes();
    let quote = bytes[i];
    let mut j = i + 1;
    while j < bytes.len() {
        if bytes[j] == quote {
            if j + 1 < bytes.len() && bytes[j + 1] == quote {
                j += 2;
            } else {
                return j + 1;
            }
        } else {
            j += 1;
        }
    }
    bytes.len()
}

fn skip_sql_ws_and_comments(sql: &str, mut i: usize) -> usize {
    let bytes = sql.as_bytes();
    loop {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if let Some(next) = skip_sql_comment(sql, i) {
            i = next;
            continue;
        }
        return i;
    }
}

fn starts_with_ignore_ascii_case(sql: &str, i: usize, needle: &str) -> bool {
    sql.get(i..).is_some_and(|rest| {
        rest.len() >= needle.len() && rest[..needle.len()].eq_ignore_ascii_case(needle)
    })
}

fn is_sql_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn sql_has_paradedb_predicate(sql: &str) -> bool {
    let stripped = strip_quoted_spans(sql);
    stripped.contains("@@@")
        || stripped.contains("|||")
        || stripped.contains("&&&")
        || stripped.contains("===")
        || stripped.contains("###")
        || stripped.contains("##>")
        || stripped.contains("##")
}

fn sql_has_snippet(sql: &str) -> bool {
    let stripped = strip_quoted_spans(sql).to_ascii_lowercase();
    stripped.contains("pdb.snippet(")
        || stripped.contains("pdb.snippets(")
        || stripped.contains("pdb.snippet_positions(")
}

pub(crate) fn sql_has_score(sql: &str) -> bool {
    let stripped = strip_quoted_spans(sql).to_ascii_lowercase();
    stripped.contains("pdb.score(") || stripped.contains("pdb.explain_score(")
}

fn sql_has_fuzzy(sql: &str, values: &[Value]) -> bool {
    let stripped = strip_quoted_spans(sql).to_ascii_lowercase();
    if stripped.contains("::pdb.fuzzy(") || stripped.contains("pdb.fuzzy_term(") {
        return true;
    }
    let mut search_from = 0;
    while let Some(pos) = stripped[search_from..].find("pdb.match(") {
        let start = search_from + pos + "pdb.match(".len();
        let mut depth = 1usize;
        let mut end = stripped.len();
        for (offset, ch) in stripped[start..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        let args = &stripped[start..end];
        if args.contains("distance =>") || args.contains("distance :=") {
            return true;
        }
        search_from = end;
    }
    parse_calls_have_fuzzy(sql, values)
}

fn parse_calls_have_fuzzy(sql: &str, values: &[Value]) -> bool {
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if let Some(next) = skip_sql_comment(sql, i) {
            i = next;
            continue;
        }
        if bytes[i] == b'\'' || bytes[i] == b'"' {
            i = skip_sql_quote(sql, i);
            continue;
        }
        let at_ident_boundary = i == 0 || !is_sql_ident_byte(bytes[i - 1]);
        if at_ident_boundary
            && (starts_with_ignore_ascii_case(sql, i, "pdb.parse_with_field(")
                || starts_with_ignore_ascii_case(sql, i, "pdb.parse("))
        {
            let open = sql[i..]
                .find('(')
                .map(|offset| i + offset)
                .unwrap_or(bytes.len());
            if parse_first_arg_is_fuzzy(sql, open + 1, values) {
                return true;
            }
            i = open.saturating_add(1);
            continue;
        }
        i += 1;
    }
    false
}

fn parse_first_arg_is_fuzzy(sql: &str, start: usize, values: &[Value]) -> bool {
    let bytes = sql.as_bytes();
    let i = skip_sql_ws_and_comments(sql, start);
    if i >= bytes.len() {
        return false;
    }
    if bytes[i] == b'$' {
        let mut j = i + 1;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > i + 1
            && let Ok(index) = sql[i + 1..j].parse::<usize>()
            && let Some(Value::String(Some(text))) = values.get(index.saturating_sub(1))
        {
            return parse_query_has_fuzzy(text);
        }
        return false;
    }
    if bytes[i] == b'\'' {
        return parse_query_has_fuzzy(&read_sql_literal(sql, i));
    }
    false
}

fn read_sql_literal(sql: &str, i: usize) -> String {
    let bytes = sql.as_bytes();
    let mut j = i + 1;
    let mut lit = String::new();
    while j < bytes.len() {
        if bytes[j] == b'\'' {
            if j + 1 < bytes.len() && bytes[j + 1] == b'\'' {
                lit.push('\'');
                j += 2;
            } else {
                break;
            }
        } else {
            let ch = sql[j..].chars().next().unwrap();
            lit.push(ch);
            j += ch.len_utf8();
        }
    }
    lit
}

/// Returns `true` when a Lucene/Tantivy parse string uses unquoted fuzzy `~`.
/// Phrase slop (`"running shoes"~2`) is not treated as fuzzy.
fn parse_query_has_fuzzy(query: &str) -> bool {
    let chars: Vec<char> = query.chars().collect();
    let mut i = 0;
    let mut in_quotes = false;
    let mut in_regex = false;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' {
            i = i.saturating_add(2);
            continue;
        }
        if ch == '"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if !in_quotes && ch == '/' {
            in_regex = !in_regex;
            i += 1;
            continue;
        }
        if ch == '~' && !in_quotes && !in_regex {
            let mut j = i;
            while j > 0 {
                j -= 1;
                if !chars[j].is_whitespace() {
                    break;
                }
            }
            if i == 0 || chars[j] != '"' {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn sql_has_top_level_limit(sql: &str) -> bool {
    let stripped = strip_quoted_spans(sql);
    let bytes = stripped.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            _ if depth == 0 && bytes[i].is_ascii_alphabetic() => {
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                if stripped[start..i].eq_ignore_ascii_case("LIMIT") {
                    let rest = stripped[i..].trim_start();
                    let next_word: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if !rest.is_empty() && !next_word.eq_ignore_ascii_case("ALL") {
                        return true;
                    }
                }
            }
            _ => {
                i += 1;
            }
        }
    }
    false
}

/// Explicit BM25 score visibility policy required for `pdb.score()` projections.
///
/// BM25 IDF statistics cover every indexed row, including RLS-hidden rows and
/// dead tuples until `VACUUM`. Callers must explicitly acknowledge this with
/// [`ScoreVisibility::PrivateIndex`] before projecting scores, or pass
/// [`ScoreVisibility::Omit`] to refuse score projections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScoreVisibility {
    /// Index is private or BM25 corpus statistics are safe to expose.
    PrivateIndex,
    /// Refuse to project BM25 scores.
    Omit,
}

/// Builds `pdb.score(key)` only when `visibility` is [`ScoreVisibility::PrivateIndex`].
///
/// Returns [`ValidationError::ScoreOmittedByVisibility`] under [`ScoreVisibility::Omit`].
pub fn score_with_visibility<C: IntoColumnRef>(
    key_col: C,
    visibility: ScoreVisibility,
) -> Result<Expr, ValidationError> {
    match visibility {
        ScoreVisibility::PrivateIndex => Ok(score(key_col)),
        ScoreVisibility::Omit => Err(ValidationError::ScoreOmittedByVisibility),
    }
}

/// Builds `pdb.score(expr)` only when `visibility` is [`ScoreVisibility::PrivateIndex`].
pub fn score_expr_with_visibility(
    key_expr: Expr,
    visibility: ScoreVisibility,
) -> Result<Expr, ValidationError> {
    match visibility {
        ScoreVisibility::PrivateIndex => Ok(score_expr(key_expr)),
        ScoreVisibility::Omit => Err(ValidationError::ScoreOmittedByVisibility),
    }
}

/// Builds an additive score expression `pdb.score(k1) + pdb.score(k2) + ...`.
///
/// Works for both single-table multi-key/multi-field queries and joins.
pub fn score_sum<I, C>(keys: I, visibility: ScoreVisibility) -> Result<Expr, ValidationError>
where
    I: IntoIterator<Item = C>,
    C: IntoColumnRef,
{
    if visibility == ScoreVisibility::Omit {
        return Err(ValidationError::ScoreOmittedByVisibility);
    }
    let mut exprs: Vec<Expr> = keys.into_iter().map(score).collect();
    if exprs.is_empty() {
        return Err(ValidationError::InvalidJoinConfig(
            "score_sum requires at least one key column".to_string(),
        ));
    }
    let mut acc = exprs.remove(0);
    for next in exprs {
        acc = Expr::cust_with_exprs("($1 + $2)", [acc, next]);
    }
    Ok(acc)
}

/// Builds a positive-weighted score expression `(w1 * pdb.score(k1)) + (w2 * pdb.score(k2)) + ...`.
///
/// Every weight must be finite and strictly positive (`> 0.0`).
pub fn score_weighted<I, C>(
    weighted_keys: I,
    visibility: ScoreVisibility,
) -> Result<Expr, ValidationError>
where
    I: IntoIterator<Item = (C, f64)>,
    C: IntoColumnRef,
{
    if visibility == ScoreVisibility::Omit {
        return Err(ValidationError::ScoreOmittedByVisibility);
    }
    let items: Vec<(C, f64)> = weighted_keys.into_iter().collect();
    if items.is_empty() {
        return Err(ValidationError::InvalidJoinConfig(
            "score_weighted requires at least one (key, weight) pair".to_string(),
        ));
    }
    let mut terms = Vec::with_capacity(items.len());
    for (col, weight) in items {
        if !weight.is_finite() || weight <= 0.0 {
            return Err(ValidationError::InvalidJoinConfig(format!(
                "score_weighted requires finite positive weight, got {weight}"
            )));
        }
        let s = score(col);
        terms.push(Expr::cust_with_exprs(format!("({weight} * $1)"), [s]));
    }
    let mut acc = terms.remove(0);
    for next in terms {
        acc = Expr::cust_with_exprs("($1 + $2)", [acc, next]);
    }
    Ok(acc)
}

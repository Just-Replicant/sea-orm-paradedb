//! ParadeDB lexical query builders, options, RHS modifiers, column alias cast, and synonym expansion.
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::search::{self, ParseOptions};
//!
//! let parsed = search::parse("running AND shoes", ParseOptions::default()).unwrap();
//! let (sql, _) = Query::select()
//!     .column(Alias::new("id"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("description")).pdb_search(parsed))
//!     .and_where(Expr::col(Alias::new("rating")).pdb_term_set([4_i32, 5_i32]))
//!     .build(PostgresQueryBuilder);
//! assert!(sql.contains("pdb.parse"));
//! assert!(sql.contains("pdb.term_set"));
//! ```

use sea_query::{Expr, ExprTrait, IntoColumnRef, IntoTableRef, Value};

use crate::error::ValidationError;
use crate::expr::{
    FuzzyOptions, IntoPdbRhs, IntoPdbTermSet, MAX_FUZZY_DISTANCE, OP_SEARCH, apply_alias_cast,
    apply_boost_cast, apply_const_cast, apply_fuzzy_cast, apply_slop_cast, apply_tokenizer_cast,
    pdb_binary,
};
use crate::query::PdbQuery;
use crate::synonym;
use crate::tokenizer::Tokenizer;

pub use crate::agg::{
    Agg, AggExpr, AggOrder, AggregateVisibility, CardinalityAgg, CombineAggExpr, DateHistogramAgg,
    FN_AGG, FN_COMBINE_AGG, HistogramAgg, PercentilesAgg, RangeAgg, TermsAgg, TopHitsAgg, agg,
    agg_default, combine_agg, sql_extract_agg_visibilities, try_agg,
    validate_select_agg_visibility,
};
pub use crate::proximity::{
    FN_PROX_ARRAY, FN_PROX_CLAUSE, FN_PROX_CLAUSE_IN_ORDER, FN_PROX_NOT, FN_PROX_REGEX,
    FN_PROX_TERM, FN_PROXIMITY, FN_PROXIMITY_IN_ORDER, ProximityExpr, prox_array, prox_clause,
    prox_clause_in_order, prox_not, prox_regex, prox_term, proximity, proximity_clause,
    proximity_in_order,
};
pub use crate::range::{BoundRange, PgRangeType, RangeLimit, range_bound, range_term_bound};
pub use crate::scoring::{
    FN_EXPLAIN_SCORE, FN_SCORE, FN_SNIPPET, FN_SNIPPET_POSITIONS, FN_SNIPPETS, SnippetOptions,
    SnippetPositionsOptions, SnippetSortBy, SnippetsOptions, decode_snippet_positions,
    explain_score, explain_score_expr, score, score_expr, select_has_fuzzy, select_has_limit,
    select_has_paradedb_predicate, select_has_score, select_has_snippet, snippet, snippet_expr,
    snippet_for_select, snippet_positions, snippet_positions_expr, snippet_positions_for_select,
    snippet_positions_json_expr, snippets, snippets_expr, snippets_for_select,
    validate_result_alias, validate_select_for_score, validate_select_for_snippet,
    validate_select_limit,
};
pub use crate::synonym::{FN_EXPAND, expand_subquery};

/// ParadeDB match-all query function (`pdb.all`).
pub const FN_ALL: &str = "pdb.all";
/// ParadeDB match-none query function (`pdb.empty`).
pub const FN_EMPTY: &str = "pdb.empty";
/// ParadeDB query-parser function (`pdb.parse`).
pub const FN_PARSE: &str = "pdb.parse";
/// ParadeDB field-scoped query-parser function (`pdb.parse_with_field`).
pub const FN_PARSE_WITH_FIELD: &str = "pdb.parse_with_field";
/// ParadeDB generalized match function (`pdb.match`).
pub const FN_MATCH: &str = "pdb.match";
/// ParadeDB match disjunction function (`pdb.match_disjunction`).
pub const FN_MATCH_DISJUNCTION: &str = "pdb.match_disjunction";
/// ParadeDB match conjunction function (`pdb.match_conjunction`).
pub const FN_MATCH_CONJUNCTION: &str = "pdb.match_conjunction";
/// ParadeDB exact term function (`pdb.term`).
pub const FN_TERM: &str = "pdb.term";
/// ParadeDB term-set function (`pdb.term_set`).
pub const FN_TERM_SET: &str = "pdb.term_set";
/// ParadeDB fuzzy term function (`pdb.fuzzy_term`).
pub const FN_FUZZY_TERM: &str = "pdb.fuzzy_term";
/// ParadeDB phrase function (`pdb.phrase`).
pub const FN_PHRASE: &str = "pdb.phrase";
/// ParadeDB pretokenized phrase function (`pdb.phrase_array`).
pub const FN_PHRASE_ARRAY: &str = "pdb.phrase_array";
/// ParadeDB phrase-prefix autocomplete function (`pdb.phrase_prefix`).
pub const FN_PHRASE_PREFIX: &str = "pdb.phrase_prefix";
/// ParadeDB regex term function (`pdb.regex`).
pub const FN_REGEX: &str = "pdb.regex";
/// ParadeDB regex phrase function (`pdb.regex_phrase`).
pub const FN_REGEX_PHRASE: &str = "pdb.regex_phrase";
/// ParadeDB range query function (`pdb.range`).
pub const FN_RANGE: &str = "pdb.range";
/// ParadeDB range-term query function (`pdb.range_term`).
pub const FN_RANGE_TERM: &str = "pdb.range_term";
/// ParadeDB More Like This query function (`pdb.more_like_this`).
pub const FN_MORE_LIKE_THIS: &str = "pdb.more_like_this";
/// ParadeDB field-existence query function (`pdb.exists`).
pub const FN_EXISTS: &str = "pdb.exists";

/// Default maximum character length accepted by [`parse`] and [`parse_with_field`].
pub const MAX_PARSE_QUERY_LEN: usize = 512;

/// Maximum character length accepted by [`regex`], [`regex_phrase`], and proximity regexes.
pub const MAX_REGEX_PATTERN_LEN: usize = 512;

/// Options for `pdb.parse` and `pdb.parse_with_field`.
///
/// Defaults to strict parsing (`lenient = None`, ParadeDB default `false`),
/// disjunctive terms (`conjunction_mode = None`), and a maximum query length of
/// [`MAX_PARSE_QUERY_LEN`] (512 characters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseOptions {
    /// When `Some(true)`, ignore invalid query-parser syntax instead of erroring.
    pub lenient: Option<bool>,
    /// When `Some(true)`, combine bare terms with `AND` instead of `OR`.
    pub conjunction_mode: Option<bool>,
    /// Maximum allowed query length in Unicode characters (default 512).
    ///
    /// Callers may lower this cap. Values above [`MAX_PARSE_QUERY_LEN`] are rejected.
    pub max_length: usize,
}

impl Default for ParseOptions {
    fn default() -> Self {
        Self {
            lenient: None,
            conjunction_mode: None,
            max_length: MAX_PARSE_QUERY_LEN,
        }
    }
}

impl ParseOptions {
    /// Sets `lenient => enabled`.
    #[must_use]
    pub const fn lenient(mut self, enabled: bool) -> Self {
        self.lenient = Some(enabled);
        self
    }

    /// Sets `conjunction_mode => enabled`.
    #[must_use]
    pub const fn conjunction_mode(mut self, enabled: bool) -> Self {
        self.conjunction_mode = Some(enabled);
        self
    }

    /// Lowers the maximum allowed query length in characters (`1..=512`).
    #[must_use]
    pub const fn max_length(mut self, max_length: usize) -> Self {
        self.max_length = max_length;
        self
    }

    /// Validates that `max_length` stays within `1..=`[`MAX_PARSE_QUERY_LEN`].
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.max_length == 0 || self.max_length > MAX_PARSE_QUERY_LEN {
            return Err(ValidationError::InvalidParseMaxLength(self.max_length));
        }
        Ok(())
    }
}

/// Options for `pdb.match(value, ...)`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatchOptions {
    /// Optional typed tokenizer override rendered as ParadeDB match JSON.
    pub tokenizer: Option<Tokenizer>,
    /// Optional fuzzy edit distance (`0..=2`).
    pub distance: Option<u8>,
    /// Optional transposition-cost-one flag for fuzzy matching.
    pub transposition_cost_one: Option<bool>,
    /// Optional prefix matching flag.
    pub prefix: Option<bool>,
    /// When `Some(true)`, require all tokens (`AND`) instead of any token (`OR`).
    pub conjunction_mode: Option<bool>,
}

impl MatchOptions {
    /// Sets the `tokenizer` override from a typed [`Tokenizer`].
    #[must_use]
    pub fn tokenizer(mut self, tokenizer: Tokenizer) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    /// Sets the fuzzy edit `distance` (`0..=2`).
    #[must_use]
    pub const fn distance(mut self, distance: u8) -> Self {
        self.distance = Some(distance);
        self
    }

    /// Sets `transposition_cost_one`.
    #[must_use]
    pub const fn transposition_cost_one(mut self, enabled: bool) -> Self {
        self.transposition_cost_one = Some(enabled);
        self
    }

    /// Sets `prefix`.
    #[must_use]
    pub const fn prefix(mut self, enabled: bool) -> Self {
        self.prefix = Some(enabled);
        self
    }

    /// Sets `conjunction_mode`.
    #[must_use]
    pub const fn conjunction_mode(mut self, enabled: bool) -> Self {
        self.conjunction_mode = Some(enabled);
        self
    }

    /// Validates fuzzy distance bounds and the optional tokenizer override.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if let Some(d) = self.distance
            && d > MAX_FUZZY_DISTANCE
        {
            return Err(ValidationError::InvalidFuzzyDistance(d));
        }
        if let Some(tokenizer) = &self.tokenizer {
            tokenizer.to_match_json()?;
        }
        Ok(())
    }
}

/// Options for `pdb.fuzzy_term(value, ...)`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FuzzyTermOptions {
    /// Optional fuzzy edit distance (`0..=2`).
    pub distance: Option<u8>,
    /// Optional transposition-cost-one flag.
    pub transposition_cost_one: Option<bool>,
    /// Optional prefix matching flag.
    pub prefix: Option<bool>,
}

impl FuzzyTermOptions {
    /// Sets the fuzzy edit `distance` (`0..=2`).
    #[must_use]
    pub const fn distance(mut self, distance: u8) -> Self {
        self.distance = Some(distance);
        self
    }

    /// Sets `transposition_cost_one`.
    #[must_use]
    pub const fn transposition_cost_one(mut self, enabled: bool) -> Self {
        self.transposition_cost_one = Some(enabled);
        self
    }

    /// Sets `prefix`.
    #[must_use]
    pub const fn prefix(mut self, enabled: bool) -> Self {
        self.prefix = Some(enabled);
        self
    }

    /// Validates fuzzy distance bounds.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if let Some(d) = self.distance
            && d > MAX_FUZZY_DISTANCE
        {
            return Err(ValidationError::InvalidFuzzyDistance(d));
        }
        Ok(())
    }
}

/// Options for `pdb.regex_phrase(regexes, ...)`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RegexPhraseOptions {
    /// Maximum allowed phrase slop (default 0).
    pub slop: Option<u32>,
    /// Maximum number of term expansions per regex token.
    pub max_expansions: Option<u32>,
}

impl RegexPhraseOptions {
    /// Sets `slop`.
    #[must_use]
    pub const fn slop(mut self, slop: u32) -> Self {
        self.slop = Some(slop);
        self
    }

    /// Sets `max_expansions`.
    #[must_use]
    pub const fn max_expansions(mut self, max_expansions: u32) -> Self {
        self.max_expansions = Some(max_expansions);
        self
    }

    /// Rejects `max_expansions = 0`.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if let Some(0) = self.max_expansions {
            return Err(ValidationError::InvalidMaxExpansion {
                option: "max_expansions",
                value: 0,
            });
        }
        Ok(())
    }
}

/// Range relation for `pdb.range_term(range, relation)`.
///
/// These names follow ParadeDB's documented semantics:
///
/// - [`Self::Intersects`]: indexed ranges that share at least one point with the query range
/// - [`Self::Contains`]: indexed ranges contained by the query range (`query_range @> field`)
/// - [`Self::Within`]: indexed ranges that contain the query range (`field @> query_range`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeTermRelation {
    /// Match indexed ranges that share at least one point with the query range.
    Intersects,
    /// Match indexed ranges contained by the query range.
    Contains,
    /// Match indexed ranges that contain the query range.
    Within,
}

impl RangeTermRelation {
    /// Returns the ParadeDB SQL relation string.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Intersects => "Intersects",
            Self::Contains => "Contains",
            Self::Within => "Within",
        }
    }
}

/// Options for `pdb.more_like_this(...)`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoreLikeThisOptions {
    /// Top-level indexed fields to consider. JSON field paths are rejected.
    pub fields: Option<Vec<String>>,
    /// Minimum term frequency in the source document.
    pub min_term_frequency: Option<u32>,
    /// Minimum document frequency across the index.
    pub min_doc_frequency: Option<u32>,
    /// Maximum document frequency across the index.
    pub max_doc_frequency: Option<u32>,
    /// Maximum number of query terms extracted (ParadeDB default 25).
    pub max_query_terms: Option<u32>,
    /// Minimum word length in characters.
    pub min_word_length: Option<u32>,
    /// Maximum word length in characters.
    pub max_word_length: Option<u32>,
    /// Custom stopwords to exclude from extracted terms.
    pub stopwords: Option<Vec<String>>,
}

impl MoreLikeThisOptions {
    /// Restricts similarity matching to the given top-level indexed field names.
    #[must_use]
    pub fn fields<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.fields = Some(fields.into_iter().map(Into::into).collect());
        self
    }

    /// Sets `min_term_frequency`.
    #[must_use]
    pub const fn min_term_frequency(mut self, n: u32) -> Self {
        self.min_term_frequency = Some(n);
        self
    }

    /// Sets `min_doc_frequency`.
    #[must_use]
    pub const fn min_doc_frequency(mut self, n: u32) -> Self {
        self.min_doc_frequency = Some(n);
        self
    }

    /// Sets `max_doc_frequency`.
    #[must_use]
    pub const fn max_doc_frequency(mut self, n: u32) -> Self {
        self.max_doc_frequency = Some(n);
        self
    }

    /// Sets `max_query_terms`.
    #[must_use]
    pub const fn max_query_terms(mut self, n: u32) -> Self {
        self.max_query_terms = Some(n);
        self
    }

    /// Sets `min_word_length`.
    #[must_use]
    pub const fn min_word_length(mut self, n: u32) -> Self {
        self.min_word_length = Some(n);
        self
    }

    /// Sets `max_word_length`.
    #[must_use]
    pub const fn max_word_length(mut self, n: u32) -> Self {
        self.max_word_length = Some(n);
        self
    }

    /// Sets custom `stopwords`.
    #[must_use]
    pub fn stopwords<I, S>(mut self, stopwords: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.stopwords = Some(stopwords.into_iter().map(Into::into).collect());
        self
    }

    /// Validates all options and rejects JSON field paths in `fields`.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if let Some(fields) = &self.fields {
            if fields.is_empty() {
                return Err(ValidationError::InvalidMoreLikeThisOption {
                    option: "fields",
                    reason: "fields array must not be empty when specified",
                });
            }
            for field in fields {
                if field.is_empty()
                    || field.contains('.')
                    || field.contains("->")
                    || field.contains('[')
                {
                    return Err(ValidationError::InvalidMoreLikeThisJsonField(field.clone()));
                }
            }
        }
        if let Some(0) = self.min_term_frequency {
            return Err(ValidationError::InvalidMoreLikeThisOption {
                option: "min_term_frequency",
                reason: "must be >= 1",
            });
        }
        if let Some(0) = self.min_doc_frequency {
            return Err(ValidationError::InvalidMoreLikeThisOption {
                option: "min_doc_frequency",
                reason: "must be >= 1",
            });
        }
        if let Some(0) = self.max_doc_frequency {
            return Err(ValidationError::InvalidMoreLikeThisOption {
                option: "max_doc_frequency",
                reason: "must be >= 1",
            });
        }
        if let (Some(min), Some(max)) = (self.min_doc_frequency, self.max_doc_frequency)
            && min > max
        {
            return Err(ValidationError::InvalidMoreLikeThisOption {
                option: "min_doc_frequency",
                reason: "must be <= max_doc_frequency",
            });
        }
        if let Some(0) = self.max_query_terms {
            return Err(ValidationError::InvalidMoreLikeThisOption {
                option: "max_query_terms",
                reason: "must be >= 1",
            });
        }
        if let (Some(min), Some(max)) = (self.min_word_length, self.max_word_length)
            && min > max
        {
            return Err(ValidationError::InvalidMoreLikeThisOption {
                option: "min_word_length",
                reason: "must be <= max_word_length",
            });
        }
        Ok(())
    }
}

/// Wraps a raw SeaQuery [`Expr`] as a typed [`PdbQuery`].
#[must_use]
pub fn query(expr: impl Into<Expr>) -> PdbQuery {
    PdbQuery::from_expr(expr.into())
}

/// Builds `pdb.all()` — matches every indexed row.
#[must_use]
pub fn all() -> PdbQuery {
    PdbQuery::from_expr(Expr::cust(format!("{FN_ALL}()")))
}

/// Builds `pdb.empty()` — matches no rows.
#[must_use]
pub fn empty() -> PdbQuery {
    PdbQuery::from_expr(Expr::cust(format!("{FN_EMPTY}()")))
}

/// Builds `pdb.exists()` — matches rows where the field exists in the index.
///
/// ParadeDB requires the searched field to be indexed with `columnar=true`.
/// For a text field, use a tokenizer such as
/// `pdb.unicode_words('columnar=true')`.
#[must_use]
pub fn exists() -> PdbQuery {
    PdbQuery::from_expr(Expr::cust(format!("{FN_EXISTS}()")))
}

fn build_parse_call(
    fn_name: &str,
    query_str: impl Into<String>,
    opts: ParseOptions,
) -> Result<PdbQuery, ValidationError> {
    opts.validate()?;
    let query_str = query_str.into();
    if query_str.trim().is_empty() {
        return Err(ValidationError::EmptyParseQuery);
    }
    let char_len = query_str.chars().count();
    if char_len > opts.max_length {
        return Err(ValidationError::ParseQueryTooLong {
            len: char_len,
            max: opts.max_length,
        });
    }

    let mut args = vec![Expr::val(query_str)];
    let mut parts = vec!["$1".to_string()];

    if let Some(lenient) = opts.lenient {
        args.push(Expr::val(lenient));
        parts.push(format!("lenient => ${}", args.len()));
    }
    if let Some(conjunction_mode) = opts.conjunction_mode {
        args.push(Expr::val(conjunction_mode));
        parts.push(format!("conjunction_mode => ${}", args.len()));
    }

    let sql = format!("{fn_name}({})", parts.join(", "));
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(sql, args)))
}

/// Builds `pdb.parse($1[, lenient => ...][, conjunction_mode => ...])`.
///
/// Enforces non-empty query text and the configured character length cap (512 by default).
pub fn parse(
    query_str: impl Into<String>,
    opts: ParseOptions,
) -> Result<PdbQuery, ValidationError> {
    build_parse_call(FN_PARSE, query_str, opts)
}

/// Builds `pdb.parse_with_field($1[, lenient => ...][, conjunction_mode => ...])`.
///
/// Parses Tantivy query syntax relative to the column on the left-hand side of `@@@`.
pub fn parse_with_field(
    query_str: impl Into<String>,
    opts: ParseOptions,
) -> Result<PdbQuery, ValidationError> {
    build_parse_call(FN_PARSE_WITH_FIELD, query_str, opts)
}

/// Builds `pdb.match($1[, tokenizer => ...][, distance => ...][, transposition_cost_one => ...][, prefix => ...][, conjunction_mode => ...])`.
pub fn match_query(
    value: impl Into<String>,
    opts: MatchOptions,
) -> Result<PdbQuery, ValidationError> {
    opts.validate()?;
    let value = require_query_text(value.into())?;

    let mut args = vec![Expr::val(value)];
    let mut parts = vec!["$1".to_string()];

    if let Some(tokenizer) = opts.tokenizer {
        args.push(Expr::val(tokenizer.to_match_json()?));
        parts.push(format!("tokenizer => ${}", args.len()));
    }
    if let Some(distance) = opts.distance {
        args.push(Expr::val(i32::from(distance)));
        parts.push(format!("distance => ${}", args.len()));
    }
    if let Some(tc) = opts.transposition_cost_one {
        args.push(Expr::val(tc));
        parts.push(format!("transposition_cost_one => ${}", args.len()));
    }
    if let Some(prefix) = opts.prefix {
        args.push(Expr::val(prefix));
        parts.push(format!("prefix => ${}", args.len()));
    }
    if let Some(conjunction_mode) = opts.conjunction_mode {
        args.push(Expr::val(conjunction_mode));
        parts.push(format!("conjunction_mode => ${}", args.len()));
    }

    let sql = format!("{FN_MATCH}({})", parts.join(", "));
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(sql, args)))
}

/// Builds `pdb.match_disjunction($1)` (function form of `|||`).
pub fn match_disjunction(value: impl Into<String>) -> Result<PdbQuery, ValidationError> {
    let value = require_query_text(value.into())?;
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_MATCH_DISJUNCTION}($1)"),
        [Expr::val(value)],
    )))
}

/// Builds `pdb.match_disjunction($1)` from a pre-split token array (`text[]`).
pub fn match_disjunction_array<I, S>(terms: I) -> Result<PdbQuery, ValidationError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let owned = require_tokens("pdb.match_disjunction", terms)?;
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_MATCH_DISJUNCTION}($1)"),
        [Expr::val(owned)],
    )))
}

/// Builds `pdb.match_conjunction($1)` (function form of `&&&`).
pub fn match_conjunction(value: impl Into<String>) -> Result<PdbQuery, ValidationError> {
    let value = require_query_text(value.into())?;
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_MATCH_CONJUNCTION}($1)"),
        [Expr::val(value)],
    )))
}

/// Builds `pdb.match_conjunction($1)` from a pre-split token array (`text[]`).
pub fn match_conjunction_array<I, S>(terms: I) -> Result<PdbQuery, ValidationError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let owned = require_tokens("pdb.match_conjunction", terms)?;
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_MATCH_CONJUNCTION}($1)"),
        [Expr::val(owned)],
    )))
}

/// Builds `pdb.term($1)` (function form of `===`).
#[must_use]
pub fn term<V: Into<Value>>(value: V) -> PdbQuery {
    PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_TERM}($1)"),
        [Expr::val(value.into())],
    ))
}

/// Builds `pdb.term_set($1)` for any scalar array (`text[]`, `int4[]`, etc.).
///
/// Use this builder, not `===`, for numeric arrays. Empty arrays bind cleanly
/// and match 0 rows.
#[must_use]
pub fn term_set(values: impl IntoPdbTermSet) -> PdbQuery {
    PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_TERM_SET}($1)"),
        [values.into_pdb_term_set()],
    ))
}

/// Builds `pdb.phrase($1)` (optionally with `::pdb.slop(n)`).
pub fn phrase(value: impl Into<String>, slop: Option<u32>) -> Result<PdbQuery, ValidationError> {
    let value = require_query_text(value.into())?;
    let base = PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_PHRASE}($1)"),
        [Expr::val(value)],
    ));
    Ok(match slop {
        Some(s) => base.slop(s),
        None => base,
    })
}

/// Builds `pdb.phrase($1[, slop => $2])` from a token array (`text[]`).
pub fn phrase_tokens<I, S>(terms: I, slop: Option<u32>) -> Result<PdbQuery, ValidationError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let owned = require_tokens("pdb.phrase", terms)?;
    let expr = match slop {
        Some(s) => Expr::cust_with_exprs(
            format!("{FN_PHRASE}($1, slop => $2)"),
            [Expr::val(owned), Expr::val(s as i32)],
        ),
        None => Expr::cust_with_exprs(format!("{FN_PHRASE}($1)"), [Expr::val(owned)]),
    };
    Ok(PdbQuery::from_expr(expr))
}

/// Builds `pdb.phrase_array($1)` for pretokenized phrase matching.
pub fn phrase_array<I, S>(terms: I) -> Result<PdbQuery, ValidationError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let owned = require_tokens("pdb.phrase_array", terms)?;
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_PHRASE_ARRAY}($1)"),
        [Expr::val(owned)],
    )))
}

/// Builds `pdb.phrase_prefix($1[, max_expansion => $2])`.
pub fn phrase_prefix<I, S>(
    terms: I,
    max_expansion: Option<u32>,
) -> Result<PdbQuery, ValidationError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let owned = require_tokens("pdb.phrase_prefix", terms).map_err(|err| match err {
        ValidationError::EmptyTokenArray(_) => ValidationError::EmptyPhrasePrefix,
        other => other,
    })?;
    if let Some(0) = max_expansion {
        return Err(ValidationError::InvalidMaxExpansion {
            option: "max_expansion",
            value: 0,
        });
    }
    let expr = match max_expansion {
        Some(max) => Expr::cust_with_exprs(
            format!("{FN_PHRASE_PREFIX}($1, max_expansion => $2)"),
            [Expr::val(owned), Expr::val(max as i32)],
        ),
        None => Expr::cust_with_exprs(format!("{FN_PHRASE_PREFIX}($1)"), [Expr::val(owned)]),
    };
    Ok(PdbQuery::from_expr(expr))
}

/// Validates a regex query pattern: non-empty and at most [`MAX_REGEX_PATTERN_LEN`] characters.
pub(crate) fn validate_regex_pattern(pattern: &str) -> Result<(), ValidationError> {
    if pattern.is_empty() {
        return Err(ValidationError::EmptyRegexPattern);
    }
    let len = pattern.chars().count();
    if len > MAX_REGEX_PATTERN_LEN {
        return Err(ValidationError::RegexPatternTooLong {
            len,
            max: MAX_REGEX_PATTERN_LEN,
        });
    }
    Ok(())
}

/// Builds `pdb.regex($1)`.
pub fn regex(pattern: impl Into<String>) -> Result<PdbQuery, ValidationError> {
    let pattern = pattern.into();
    validate_regex_pattern(&pattern)?;
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_REGEX}($1)"),
        [Expr::val(pattern)],
    )))
}

/// Builds `pdb.regex_phrase($1[, slop => ...][, max_expansions => ...])`.
pub fn regex_phrase<I, S>(
    patterns: I,
    opts: RegexPhraseOptions,
) -> Result<PdbQuery, ValidationError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    opts.validate()?;
    let owned: Vec<String> = patterns.into_iter().map(Into::into).collect();
    if owned.is_empty() {
        return Err(ValidationError::EmptyRegexPhrase);
    }
    for pattern in &owned {
        validate_regex_pattern(pattern)?;
    }

    let mut args = vec![Expr::val(owned)];
    let mut parts = vec!["$1".to_string()];

    if let Some(slop) = opts.slop {
        args.push(Expr::val(slop as i32));
        parts.push(format!("slop => ${}", args.len()));
    }
    if let Some(max_exp) = opts.max_expansions {
        args.push(Expr::val(max_exp as i32));
        parts.push(format!("max_expansions => ${}", args.len()));
    }

    let sql = format!("{FN_REGEX_PHRASE}({})", parts.join(", "));
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(sql, args)))
}

/// Builds `pdb.range($1::<range_type>)` from a validated [`BoundRange`].
///
/// The range literal is bound as text and cast to an allowlisted PostgreSQL range
/// type so `pdb.range` is not left with an untyped `unknown` argument.
#[must_use]
pub fn range(range: BoundRange) -> PdbQuery {
    range_bound(range)
}

/// Builds `pdb.range($1)` from a pre-typed PostgreSQL range [`Expr`].
///
/// The expression must already carry a range type, for example `$1::int4range`.
/// Untyped bound text fails at query time with `function pdb.range(unknown) is not unique`.
/// Prefer [`range`] with [`BoundRange`] for ordinary callers.
#[must_use]
pub fn range_expr(range_expr: impl Into<Expr>) -> PdbQuery {
    PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_RANGE}($1)"),
        [range_expr.into()],
    ))
}

/// Builds `pdb.range_term($1)` for matching PostgreSQL range columns containing a scalar value.
#[must_use]
pub fn range_term_value<V: Into<Value>>(value: V) -> PdbQuery {
    PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_RANGE_TERM}($1)"),
        [Expr::val(value.into())],
    ))
}

/// Builds `pdb.range_term($1::<range_type>, '<relation>')` from a validated [`BoundRange`].
///
/// The relation is rendered as an allowlisted SQL literal so PostgreSQL can coerce it
/// to the ParadeDB range-relation enum. The range literal is bound as text and cast
/// to an allowlisted range type.
#[must_use]
pub fn range_term(range: BoundRange, relation: RangeTermRelation) -> PdbQuery {
    range_term_bound(range, relation)
}

/// Builds `pdb.range_term($1, '<relation>')` from a pre-typed PostgreSQL range [`Expr`].
///
/// The expression must already carry a range type, for example `$1::int4range`.
/// Untyped bound text fails at query time with `function pdb.range_term(unknown, ...) is not unique`.
/// Prefer [`range_term`] with [`BoundRange`] for ordinary callers.
#[must_use]
pub fn range_term_expr(range_expr: impl Into<Expr>, relation: RangeTermRelation) -> PdbQuery {
    PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_RANGE_TERM}($1, '{}')", relation.as_str()),
        [range_expr.into()],
    ))
}

/// Builds `pdb.fuzzy_term($1[, distance => ...][, transposition_cost_one => ...][, prefix => ...])`.
pub fn fuzzy_term(
    value: impl Into<String>,
    opts: FuzzyTermOptions,
) -> Result<PdbQuery, ValidationError> {
    opts.validate()?;
    let value = require_query_text(value.into())?;

    let mut args = vec![Expr::val(value)];
    let mut parts = vec!["$1".to_string()];

    if let Some(distance) = opts.distance {
        args.push(Expr::val(i32::from(distance)));
        parts.push(format!("distance => ${}", args.len()));
    }
    if let Some(tc) = opts.transposition_cost_one {
        args.push(Expr::val(tc));
        parts.push(format!("transposition_cost_one => ${}", args.len()));
    }
    if let Some(prefix) = opts.prefix {
        args.push(Expr::val(prefix));
        parts.push(format!("prefix => ${}", args.len()));
    }

    let sql = format!("{FN_FUZZY_TERM}({})", parts.join(", "));
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(sql, args)))
}

fn build_more_like_this(
    first_arg: Expr,
    first_sql: &str,
    opts: MoreLikeThisOptions,
) -> Result<PdbQuery, ValidationError> {
    opts.validate()?;

    let mut args = vec![first_arg];
    let mut parts = vec![first_sql.to_string()];

    if let Some(fields) = opts.fields {
        args.push(Expr::val(fields));
        parts.push(format!("fields => ${}", args.len()));
    }
    if let Some(v) = opts.min_term_frequency {
        args.push(Expr::val(v as i32));
        parts.push(format!("min_term_frequency => ${}", args.len()));
    }
    if let Some(v) = opts.min_doc_frequency {
        args.push(Expr::val(v as i32));
        parts.push(format!("min_doc_frequency => ${}", args.len()));
    }
    if let Some(v) = opts.max_doc_frequency {
        args.push(Expr::val(v as i32));
        parts.push(format!("max_doc_frequency => ${}", args.len()));
    }
    if let Some(v) = opts.max_query_terms {
        args.push(Expr::val(v as i32));
        parts.push(format!("max_query_terms => ${}", args.len()));
    }
    if let Some(v) = opts.min_word_length {
        args.push(Expr::val(v as i32));
        parts.push(format!("min_word_length => ${}", args.len()));
    }
    if let Some(v) = opts.max_word_length {
        args.push(Expr::val(v as i32));
        parts.push(format!("max_word_length => ${}", args.len()));
    }
    if let Some(stopwords) = opts.stopwords {
        args.push(Expr::val(stopwords));
        parts.push(format!("stopwords => ${}", args.len()));
    }

    let sql = format!("{FN_MORE_LIKE_THIS}({})", parts.join(", "));
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(sql, args)))
}

/// Builds `pdb.more_like_this(id, ...)` for document similarity by unique key value.
///
/// Use on the right-hand side of `key_col @@@ ...` (or via `key_col.pdb_more_like_this_id(...)`).
pub fn more_like_this_id<V: Into<Value>>(
    id: V,
    opts: MoreLikeThisOptions,
) -> Result<PdbQuery, ValidationError> {
    build_more_like_this(Expr::val(id.into()), "$1", opts)
}

/// Builds `pdb.more_like_this(doc_json_text, ...)` for document similarity against
/// a JSON object document.
///
/// The document is bound as text and cast with `$1::text` so PostgreSQL selects
/// the document overload instead of `more_like_this(anyelement)`.
///
/// ParadeDB's document overload has no `fields` argument. Restrict matching by
/// putting the desired field names in the JSON object keys.
pub fn more_like_this_doc(
    doc: &serde_json::Value,
    opts: MoreLikeThisOptions,
) -> Result<PdbQuery, ValidationError> {
    if !doc.is_object() {
        return Err(ValidationError::InvalidMoreLikeThisDocument);
    }
    if opts.fields.is_some() {
        return Err(ValidationError::MoreLikeThisDocumentRejectsFields);
    }
    let json_text = doc.to_string();
    build_more_like_this(Expr::val(json_text), "$1::text", opts)
}

/// Casts an indexed column to an aliased field: `"col"::pdb.alias('name')`.
///
/// Validates the alias against `[A-Za-z_][A-Za-z0-9_]*` (1..=63 ASCII characters).
pub fn alias<C: IntoColumnRef>(col: C, alias_name: &str) -> Result<Expr, ValidationError> {
    apply_alias_cast(Expr::col(col), alias_name)
}

/// Builds a table-level ParadeDB predicate: `"table" @@@ query`.
///
/// Accepts any [`IntoTableRef`], including schema-qualified tables such as
/// `("shop", "mock_items")`, and renders `"shop"."mock_items" @@@ query`.
/// Useful for `mock_items @@@ pdb.parse(...)` and `mock_items @@@ pdb.all()`.
#[must_use]
pub fn table_search<T: IntoTableRef>(table: T, query: impl Into<PdbQuery>) -> Expr {
    let table_sql = crate::indexing::render_table_ref(&table.into_table_ref());
    pdb_binary(Expr::cust(table_sql), OP_SEARCH, query.into().into_expr())
}

/// Applies `::pdb.fuzzy(distance)` to a right-hand-side query value (`0..=2`).
pub fn fuzzy(rhs: impl IntoPdbRhs, distance: u8) -> Result<Expr, ValidationError> {
    apply_fuzzy_cast(rhs.into_pdb_rhs(), FuzzyOptions::new(distance))
}

/// Applies `::pdb.fuzzy(distance[, prefix[, transposition_cost_one]])` to a right-hand-side query value.
pub fn fuzzy_with(rhs: impl IntoPdbRhs, opts: FuzzyOptions) -> Result<Expr, ValidationError> {
    apply_fuzzy_cast(rhs.into_pdb_rhs(), opts)
}

/// Applies `::pdb.boost(factor)` to a right-hand-side query value.
///
/// `factor` must be finite and within ParadeDB's documented range `-2048..=2048`.
pub fn boost(rhs: impl IntoPdbRhs, factor: f32) -> Result<Expr, ValidationError> {
    apply_boost_cast(rhs.into_pdb_rhs(), factor)
}

/// Applies `::pdb.const(score)` to a right-hand-side query value.
pub fn const_score(rhs: impl IntoPdbRhs, score: f32) -> Result<Expr, ValidationError> {
    apply_const_cast(rhs.into_pdb_rhs(), score)
}

/// Applies `::pdb.slop(distance)` to a right-hand-side phrase value.
#[must_use]
pub fn slop(rhs: impl IntoPdbRhs, distance: u32) -> Expr {
    apply_slop_cast(rhs.into_pdb_rhs(), distance)
}

/// Applies a search-time tokenizer override cast (`::<tokenizer>`) to a right-hand-side query value.
pub fn tokenize(rhs: impl IntoPdbRhs, tokenizer: &Tokenizer) -> Result<Expr, ValidationError> {
    apply_tokenizer_cast(rhs.into_pdb_rhs(), tokenizer)
}

/// Builds a synonym expansion subquery: `(SELECT pdb.expand($1, "rule") FROM "synonyms")`.
///
/// Re-exported from [`crate::synonym::expand_subquery`].
pub fn expand_synonym<C: IntoColumnRef, T: IntoTableRef>(
    query_str: impl Into<String>,
    rule_column: C,
    table: T,
) -> Result<PdbQuery, ValidationError> {
    synonym::expand_subquery(query_str, rule_column, table)
}

pub(crate) fn require_query_text(value: String) -> Result<String, ValidationError> {
    if value.trim().is_empty() {
        Err(ValidationError::EmptyQueryValue)
    } else {
        Ok(value)
    }
}

fn require_tokens<I, S>(builder: &'static str, terms: I) -> Result<Vec<String>, ValidationError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let owned: Vec<String> = terms.into_iter().map(Into::into).collect();
    if owned.is_empty() {
        return Err(ValidationError::EmptyTokenArray(builder));
    }
    if owned.iter().any(|term| term.trim().is_empty()) {
        return Err(ValidationError::EmptyQueryValue);
    }
    Ok(owned)
}

pub use crate::scoring::{
    ScoreVisibility, score_expr_with_visibility, score_sum, score_weighted, score_with_visibility,
};

/// Operator used per field by [`multi_match`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MultiMatchOperator {
    /// Match any token (`|||`, default).
    #[default]
    Any,
    /// Match all tokens (`&&&`).
    All,
    /// Match phrase (`###`).
    Phrase,
}

/// Options for [`multi_match`].
#[derive(Debug, Clone, Default)]
pub struct MultiMatchOptions {
    /// Per-field operator (default: `|||`).
    pub operator: MultiMatchOperator,
    /// Optional fuzzy distance applied to each field's query (`0..=2`).
    pub fuzzy: Option<FuzzyOptions>,
    /// Optional per-field boost weights (by field index; defaults to `1.0` / unboosted).
    pub boosts: Vec<Option<f32>>,
}

impl MultiMatchOptions {
    /// Selects the per-field operator (`|||`, `&&&`, or `###`).
    #[must_use]
    pub const fn operator(mut self, operator: MultiMatchOperator) -> Self {
        self.operator = operator;
        self
    }

    /// Enables fuzzy matching on every field.
    #[must_use]
    pub const fn fuzzy(mut self, fuzzy: FuzzyOptions) -> Self {
        self.fuzzy = Some(fuzzy);
        self
    }

    /// Sets per-field boost factors aligned with `fields`.
    #[must_use]
    pub fn boosts(mut self, boosts: impl IntoIterator<Item = Option<f32>>) -> Self {
        self.boosts = boosts.into_iter().collect();
        self
    }
}

/// Builds a single-level `OR` of per-field ParadeDB predicates so Top-K pushdown
/// stays on one query level.
///
/// ParadeDB lowers `(f1 ||| q) OR (f2 ||| q)` to a single Tantivy disjunction.
/// Never use `UNION ALL` of per-field searches followed by an outer sort.
pub fn multi_match<I, C>(
    fields: I,
    text: impl Into<String>,
    options: MultiMatchOptions,
) -> Result<Expr, ValidationError>
where
    I: IntoIterator<Item = C>,
    C: IntoColumnRef,
{
    let text = require_query_text(text.into())?;
    let cols: Vec<C> = fields.into_iter().collect();
    if cols.is_empty() {
        return Err(ValidationError::EmptyMultiMatchFields);
    }
    let op = match options.operator {
        MultiMatchOperator::Any => crate::expr::OP_OR,
        MultiMatchOperator::All => crate::expr::OP_AND,
        MultiMatchOperator::Phrase => crate::expr::OP_PHRASE,
    };

    let mut predicates = Vec::with_capacity(cols.len());
    for (idx, col) in cols.into_iter().enumerate() {
        let mut rhs = Expr::val(text.clone());
        if let Some(fuzzy_opts) = options.fuzzy {
            rhs = apply_fuzzy_cast(rhs, fuzzy_opts)?;
        }
        if let Some(Some(factor)) = options.boosts.get(idx) {
            rhs = apply_boost_cast(rhs, *factor)?;
        }
        predicates.push(pdb_binary(Expr::col(col), op, rhs));
    }

    let mut acc = predicates.remove(0);
    for next in predicates {
        acc = acc.or(next);
    }
    Ok(acc)
}

/// Options for [`autocomplete`].
#[derive(Debug, Clone, Default)]
pub struct AutocompleteOptions {
    /// Optional `edge_ngram` field alias (e.g. `title_ngram`) to combine with `pdb.phrase_prefix`.
    pub edge_ngram_alias: Option<String>,
    /// Optional `max_expansion` for `pdb.phrase_prefix`.
    pub max_expansion: Option<u32>,
    /// Optional boost on the `pdb.phrase_prefix` clause.
    pub prefix_boost: Option<f32>,
}

impl AutocompleteOptions {
    /// Combines an `edge_ngram` aliased field (`col::pdb.alias(alias)`) with `pdb.phrase_prefix`.
    #[must_use]
    pub fn edge_ngram_alias(mut self, alias: impl Into<String>) -> Self {
        self.edge_ngram_alias = Some(alias.into());
        self
    }

    /// Sets `max_expansion` on the `pdb.phrase_prefix` clause.
    #[must_use]
    pub const fn max_expansion(mut self, max: u32) -> Self {
        self.max_expansion = Some(max);
        self
    }

    /// Sets a BM25 boost on the `pdb.phrase_prefix` clause.
    #[must_use]
    pub const fn prefix_boost(mut self, factor: f32) -> Self {
        self.prefix_boost = Some(factor);
        self
    }
}

/// Builds an autocomplete predicate using `pdb.phrase_prefix` and, when configured,
/// an `edge_ngram` aliased field in a single-level `OR`.
pub fn autocomplete<C: IntoColumnRef + Clone>(
    col: C,
    prefix: impl Into<String>,
    options: AutocompleteOptions,
) -> Result<Expr, ValidationError> {
    let raw = require_query_text(prefix.into())?;
    let tokens: Vec<String> = raw.split_whitespace().map(ToOwned::to_owned).collect();
    let mut prefix_query = phrase_prefix(tokens, options.max_expansion)?;
    if let Some(factor) = options.prefix_boost {
        prefix_query = prefix_query.boost(factor)?;
    }
    let prefix_pred = pdb_binary(Expr::col(col.clone()), OP_SEARCH, prefix_query.into_expr());

    if let Some(alias_name) = options.edge_ngram_alias {
        let ngram_col = alias(col, &alias_name)?;
        let ngram_pred = pdb_binary(ngram_col, crate::expr::OP_AND, Expr::val(raw));
        Ok(ngram_pred.or(prefix_pred))
    } else {
        Ok(prefix_pred)
    }
}

/// Boolean query builder emitting SQL `AND` / `OR` / `NOT` of ParadeDB predicates,
/// which ParadeDB lowers to Tantivy boolean queries.
#[derive(Debug, Clone, Default)]
pub struct BooleanQuery {
    must: Vec<Expr>,
    should: Vec<Expr>,
    must_not: Vec<Expr>,
}

impl BooleanQuery {
    /// Creates an empty [`BooleanQuery`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a required (`AND`) predicate.
    #[must_use]
    pub fn must(mut self, predicate: Expr) -> Self {
        self.must.push(predicate);
        self
    }

    /// Adds an optional (`OR`) predicate. Multiple `should` clauses are ORed together
    /// and ANDed with any `must` / `must_not` clauses.
    #[must_use]
    pub fn should(mut self, predicate: Expr) -> Self {
        self.should.push(predicate);
        self
    }

    /// Adds an excluded (`NOT`) predicate.
    #[must_use]
    pub fn must_not(mut self, predicate: Expr) -> Self {
        self.must_not.push(predicate);
        self
    }

    /// Builds the combined SQL boolean expression.
    pub fn build(self) -> Result<Expr, ValidationError> {
        if self.must.is_empty() && self.should.is_empty() && self.must_not.is_empty() {
            return Err(ValidationError::EmptyBooleanQuery);
        }
        let mut parts: Vec<Expr> = Vec::new();
        parts.extend(self.must);
        if !self.should.is_empty() {
            let mut should_iter = self.should.into_iter();
            let mut or_acc = should_iter.next().expect("non-empty");
            for s in should_iter {
                or_acc = or_acc.or(s);
            }
            parts.push(or_acc);
        }
        for neg in self.must_not {
            parts.push(Expr::cust_with_exprs("NOT ($1)", [neg]));
        }
        let mut iter = parts.into_iter();
        let mut acc = iter.next().expect("non-empty");
        for p in iter {
            acc = acc.and(p);
        }
        Ok(acc)
    }
}

/// Creates a new [`BooleanQuery`] builder (`must` / `should` / `must_not`).
#[must_use]
pub fn boolean() -> BooleanQuery {
    BooleanQuery::new()
}

/// Emits `'<text>'::<tokenizer>::text[]` for debugging how ParadeDB tokenizes text.
pub fn tokenize_preview(
    text: impl AsRef<str>,
    tokenizer: &Tokenizer,
) -> Result<Expr, ValidationError> {
    let cast = tokenizer.to_sql_cast()?;
    let quoted = crate::tokenizer::quote_sql_string(text.as_ref());
    Ok(Expr::cust(format!("{quoted}::{cast}::text[]")))
}

/// Combines a ParadeDB predicate with an external-index predicate (e.g. GiST `ltree`
/// or PostGIS/geometric predicate) using `AND` so ParadeDB can combine a bitmap index scan.
///
/// Note: ParadeDB combines external indexes only under `AND` (`OR` / `NOT` stay ordinary SQL).
#[must_use]
pub fn external_index_and(paradedb_predicate: Expr, external_predicate: Expr) -> Expr {
    paradedb_predicate.and(external_predicate)
}

/// Merges per-value Top-K `CASE` ordering branches with `UNION ALL`, matching the
/// ParadeDB Top-K docs for discrete priority ordering without losing Top-K pushdown.
///
/// Each branch must already include its own `ORDER BY ... LIMIT`.
pub fn case_order_union_all(
    branches: Vec<sea_query::SelectStatement>,
    final_limit: u64,
) -> Result<(String, sea_query::Values), ValidationError> {
    if branches.is_empty() {
        return Err(ValidationError::EmptyCaseOrderValues);
    }
    if final_limit == 0 {
        return Err(ValidationError::InvalidJoinConfig(
            "case_order_union_all requires final_limit >= 1".to_string(),
        ));
    }
    let mut all_values = sea_query::Values(Vec::new());
    let mut rendered_branches = Vec::with_capacity(branches.len());
    for branch in branches {
        let (sql, vals) = branch.build(sea_query::PostgresQueryBuilder);
        let offset = all_values.0.len();
        let shifted = shift_placeholders(&sql, offset);
        all_values.0.extend(vals.0);
        rendered_branches.push(format!("({shifted})"));
    }
    let combined = format!(
        "SELECT * FROM ({}) AS _pdb_case_union LIMIT {final_limit}",
        rendered_branches.join(" UNION ALL ")
    );
    Ok((combined, all_values))
}

fn shift_placeholders(sql: &str, offset: usize) -> String {
    if offset == 0 {
        return sql.to_string();
    }
    let mut out = String::with_capacity(sql.len() + 16);
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut in_single = false;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            out.push('\'');
            i += 1;
            if in_single && i < bytes.len() && bytes[i] == b'\'' {
                out.push('\'');
                i += 1;
                continue;
            }
            in_single = !in_single;
            continue;
        }
        if !in_single && bytes[i] == b'$' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end].is_ascii_digit() {
                end += 1;
            }
            if let Ok(n) = sql[start..end].parse::<usize>() {
                out.push('$');
                out.push_str(&(n + offset).to_string());
                i = end;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

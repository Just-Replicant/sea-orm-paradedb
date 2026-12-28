//! ParadeDB SQL operators, RHS modifiers, and the `ParadeDbExpr` extension trait.
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::search;
//!
//! let boosted = search::boost("running shoes", 2.0).unwrap();
//! let (sql, _) = Query::select()
//!     .column(Alias::new("id"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("description")).pdb_match_any(boosted))
//!     .build(PostgresQueryBuilder);
//! assert!(sql.contains("|||"));
//! assert!(sql.contains("pdb.boost(2)"));
//! ```

use sea_query::{Expr, Value};

use crate::error::ValidationError;
use crate::indexing::VectorMetric;
use crate::query::PdbQuery;
use crate::search::{self, MoreLikeThisOptions};
use crate::tokenizer::{Tokenizer, quote_sql_string, validate_alias};
use crate::vector::{self, IntoPdbVector};

/// ParadeDB general search operator (`@@@`).
pub const OP_SEARCH: &str = "@@@";
/// ParadeDB match conjunction operator (`&&&`).
pub const OP_AND: &str = "&&&";
/// ParadeDB match disjunction operator (`|||`).
pub const OP_OR: &str = "|||";
/// ParadeDB phrase operator (`###`).
pub const OP_PHRASE: &str = "###";
/// ParadeDB unordered proximity operator (`##`).
pub const OP_PROXIMITY: &str = "##";
/// ParadeDB ordered proximity operator (`##>`).
pub const OP_PROXIMITY_ORD: &str = "##>";
/// ParadeDB exact term operator (`===`).
pub const OP_TERM: &str = "===";

/// ParadeDB boost modifier type (`pdb.boost`).
pub const PDB_TYPE_BOOST: &str = "pdb.boost";
/// ParadeDB constant-score modifier type (`pdb.const`).
pub const PDB_TYPE_CONST: &str = "pdb.const";
/// ParadeDB fuzzy modifier type (`pdb.fuzzy`).
pub const PDB_TYPE_FUZZY: &str = "pdb.fuzzy";
/// ParadeDB phrase slop modifier type (`pdb.slop`).
pub const PDB_TYPE_SLOP: &str = "pdb.slop";
/// ParadeDB query type (`pdb.query`).
pub const PDB_TYPE_QUERY: &str = "pdb.query";

/// Maximum edit distance supported by ParadeDB fuzzy queries (`0..=2`).
pub const MAX_FUZZY_DISTANCE: u8 = 2;

/// Inclusive lower bound for `::pdb.boost(factor)`.
pub const MIN_BOOST_FACTOR: f32 = -2048.0;
/// Inclusive upper bound for `::pdb.boost(factor)`.
pub const MAX_BOOST_FACTOR: f32 = 2048.0;

/// Options for the `::pdb.fuzzy(distance[, prefix[, transposition_cost_one]])` modifier cast.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FuzzyOptions {
    /// Levenshtein edit distance (`0..=2`).
    pub distance: u8,
    /// When `Some(true)`, treat the token as a prefix match.
    pub prefix: Option<bool>,
    /// When `Some(true)`, count adjacent character transpositions as edit distance 1.
    pub transposition_cost_one: Option<bool>,
}

impl FuzzyOptions {
    /// Creates fuzzy options with the given edit distance (`0..=2`).
    #[must_use]
    pub const fn new(distance: u8) -> Self {
        Self {
            distance,
            prefix: None,
            transposition_cost_one: None,
        }
    }

    /// Sets the `prefix` flag.
    #[must_use]
    pub const fn prefix(mut self, enabled: bool) -> Self {
        self.prefix = Some(enabled);
        self
    }

    /// Sets the `transposition_cost_one` flag.
    #[must_use]
    pub const fn transposition_cost_one(mut self, enabled: bool) -> Self {
        self.transposition_cost_one = Some(enabled);
        self
    }

    /// Validates edit distance bounds (`0..=2`).
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.distance > MAX_FUZZY_DISTANCE {
            return Err(ValidationError::InvalidFuzzyDistance(self.distance));
        }
        Ok(())
    }

    /// Renders the PostgreSQL type cast target, e.g. `pdb.fuzzy(2)` or `pdb.fuzzy(1, f, t)`.
    pub fn to_sql_cast(&self) -> Result<String, ValidationError> {
        self.validate()?;
        let sql = match (self.prefix, self.transposition_cost_one) {
            (None, None) => format!("{PDB_TYPE_FUZZY}({})", self.distance),
            (Some(p), None) => format!("{PDB_TYPE_FUZZY}({}, {})", self.distance, pg_bool_flag(p)),
            (p, Some(tc)) => format!(
                "{PDB_TYPE_FUZZY}({}, {}, {})",
                self.distance,
                pg_bool_flag(p.unwrap_or(false)),
                pg_bool_flag(tc),
            ),
        };
        Ok(sql)
    }
}

#[inline]
const fn pg_bool_flag(v: bool) -> &'static str {
    if v { "t" } else { "f" }
}

/// Formats a finite `f32` cleanly for PostgreSQL typmod casts such as `pdb.boost(2)` or `pdb.boost(1.5)`.
pub(crate) fn format_f32(val: f32) -> String {
    let s = format!("{val}");
    if s == "-0" { "0".to_string() } else { s }
}

pub(crate) fn apply_fuzzy_cast(expr: Expr, opts: FuzzyOptions) -> Result<Expr, ValidationError> {
    let cast = opts.to_sql_cast()?;
    Ok(Expr::cust_with_exprs(format!("$1::{cast}"), [expr]))
}

pub(crate) fn apply_boost_cast(expr: Expr, factor: f32) -> Result<Expr, ValidationError> {
    if !factor.is_finite() || !(MIN_BOOST_FACTOR..=MAX_BOOST_FACTOR).contains(&factor) {
        return Err(ValidationError::InvalidBoostFactor(factor));
    }
    let formatted = format_f32(factor);
    Ok(Expr::cust_with_exprs(
        format!("$1::{PDB_TYPE_BOOST}({formatted})"),
        [expr],
    ))
}

pub(crate) fn apply_const_cast(expr: Expr, score: f32) -> Result<Expr, ValidationError> {
    if !score.is_finite() || score < 0.0 {
        return Err(ValidationError::InvalidConstScore(score));
    }
    let formatted = format_f32(score);
    Ok(Expr::cust_with_exprs(
        format!("$1::{PDB_TYPE_CONST}({formatted})"),
        [expr],
    ))
}

pub(crate) fn apply_slop_cast(expr: Expr, distance: u32) -> Expr {
    Expr::cust_with_exprs(format!("$1::{PDB_TYPE_SLOP}({distance})"), [expr])
}

pub(crate) fn apply_tokenizer_cast(
    expr: Expr,
    tokenizer: &Tokenizer,
) -> Result<Expr, ValidationError> {
    let cast = tokenizer.to_sql_cast()?;
    Ok(Expr::cust_with_exprs(format!("$1::{cast}"), [expr]))
}

pub(crate) fn pdb_binary(lhs: Expr, op: &str, rhs: Expr) -> Expr {
    Expr::cust_with_exprs(format!("$1 {op} $2"), [lhs, rhs])
}

pub(crate) fn apply_alias_cast(expr: Expr, alias: &str) -> Result<Expr, ValidationError> {
    validate_alias(alias)?;
    let quoted = quote_sql_string(alias);
    Ok(Expr::cust_with_exprs(
        format!("$1::pdb.alias({quoted})"),
        [expr],
    ))
}

/// Conversion trait for right-hand-side values of ParadeDB lexical operators
/// (`|||`, `&&&`, `===`, `###`).
///
/// Accepts plain Rust strings, scalars, `Vec<String>` phrase/term arrays,
/// pre-built [`Expr`] expressions (such as modified casts or `pdb.expand` subqueries),
/// and [`PdbQuery`].
pub trait IntoPdbRhs {
    /// Converts this value into a SeaQuery [`Expr`].
    fn into_pdb_rhs(self) -> Expr;
}

impl IntoPdbRhs for Expr {
    fn into_pdb_rhs(self) -> Expr {
        self
    }
}

impl IntoPdbRhs for PdbQuery {
    fn into_pdb_rhs(self) -> Expr {
        self.into_expr()
    }
}

impl IntoPdbRhs for &str {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbRhs for String {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbRhs for &String {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self.as_str())
    }
}

impl IntoPdbRhs for Vec<String> {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbRhs for &[&str] {
    fn into_pdb_rhs(self) -> Expr {
        let owned: Vec<String> = self.iter().map(|s| (*s).to_string()).collect();
        Expr::val(owned)
    }
}

impl<const N: usize> IntoPdbRhs for [&str; N] {
    fn into_pdb_rhs(self) -> Expr {
        let owned: Vec<String> = self.into_iter().map(String::from).collect();
        Expr::val(owned)
    }
}

impl IntoPdbRhs for bool {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbRhs for i16 {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbRhs for i32 {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbRhs for i64 {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbRhs for f32 {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbRhs for f64 {
    fn into_pdb_rhs(self) -> Expr {
        Expr::val(self)
    }
}

/// Conversion trait for array or aggregate arguments to `pdb.term_set(...)`.
///
/// Supports string slices/arrays/vectors, numeric arrays/vectors, boolean arrays/vectors,
/// empty typed vectors, and raw SeaQuery [`Expr`] values (such as `array_agg(...)`).
pub trait IntoPdbTermSet {
    /// Converts this term set into a SeaQuery [`Expr`] passed to `pdb.term_set(...)`.
    fn into_pdb_term_set(self) -> Expr;
}

impl IntoPdbTermSet for Expr {
    fn into_pdb_term_set(self) -> Expr {
        self
    }
}

impl IntoPdbTermSet for Vec<String> {
    fn into_pdb_term_set(self) -> Expr {
        Expr::val(self)
    }
}

impl IntoPdbTermSet for &[String] {
    fn into_pdb_term_set(self) -> Expr {
        Expr::val(self.to_vec())
    }
}

impl IntoPdbTermSet for Vec<&str> {
    fn into_pdb_term_set(self) -> Expr {
        let owned: Vec<String> = self.into_iter().map(String::from).collect();
        Expr::val(owned)
    }
}

impl IntoPdbTermSet for &[&str] {
    fn into_pdb_term_set(self) -> Expr {
        let owned: Vec<String> = self.iter().map(|s| (*s).to_string()).collect();
        Expr::val(owned)
    }
}

impl<const N: usize> IntoPdbTermSet for [&str; N] {
    fn into_pdb_term_set(self) -> Expr {
        let owned: Vec<String> = self.into_iter().map(String::from).collect();
        Expr::val(owned)
    }
}

impl<const N: usize> IntoPdbTermSet for [String; N] {
    fn into_pdb_term_set(self) -> Expr {
        Expr::val(self.to_vec())
    }
}

macro_rules! impl_term_set_scalar {
    ($($ty:ty),+ $(,)?) => {
        $(
            impl IntoPdbTermSet for Vec<$ty> {
                fn into_pdb_term_set(self) -> Expr {
                    Expr::val(self)
                }
            }

            impl IntoPdbTermSet for &[$ty] {
                fn into_pdb_term_set(self) -> Expr {
                    Expr::val(self.to_vec())
                }
            }

            impl<const N: usize> IntoPdbTermSet for [$ty; N] {
                fn into_pdb_term_set(self) -> Expr {
                    Expr::val(self.to_vec())
                }
            }
        )+
    };
}

impl_term_set_scalar!(bool, i16, i32, i64, f32, f64);

/// Extension trait adding ParadeDB lexical search operators and modifier casts to SeaQuery [`Expr`].
pub trait ParadeDbExpr: Sized {
    /// Emits `self @@@ query` for any [`PdbQuery`] (builders, `pdb.all()`, `pdb.parse(...)`, proximity clauses).
    fn pdb_search(self, query: impl Into<PdbQuery>) -> Expr;

    /// Emits `self ||| rhs` (tokenized match disjunction: any token).
    fn pdb_match_any(self, rhs: impl IntoPdbRhs) -> Expr;

    /// Emits `self &&& rhs` (tokenized match conjunction: all tokens).
    fn pdb_match_all(self, rhs: impl IntoPdbRhs) -> Expr;

    /// Emits `self === rhs` (exact finalized token or scalar match).
    ///
    /// Numeric arrays are not valid `===` right-hand sides. Use [`Self::pdb_term_set`]
    /// for `int4[]` / `int8[]` membership.
    fn pdb_term(self, rhs: impl IntoPdbRhs) -> Expr;

    /// Emits `self @@@ pdb.term_set($1)` (exact match against any value in the array).
    ///
    /// Works for both text and numeric arrays. Empty arrays bind cleanly and match 0 rows.
    fn pdb_term_set(self, values: impl IntoPdbTermSet) -> Expr;

    /// Emits `self ### rhs` (ordered phrase match; combine with `.pdb_slop(n)` for slop).
    fn pdb_phrase(self, rhs: impl IntoPdbRhs) -> Expr;

    /// Emits `self::pdb.alias('<alias>')` to target an aliased tokenizer on this column.
    fn pdb_alias(self, alias: &str) -> Result<Expr, ValidationError>;

    /// Emits `self::pdb.fuzzy(distance)` with edit distance `0..=2`.
    fn pdb_fuzzy(self, distance: u8) -> Result<Expr, ValidationError>;

    /// Emits `self::pdb.fuzzy(distance[, prefix[, transposition_cost_one]])`.
    fn pdb_fuzzy_with(self, options: FuzzyOptions) -> Result<Expr, ValidationError>;

    /// Emits `self::pdb.boost(factor)` (`factor` must be finite and within `-2048..=2048`).
    fn pdb_boost(self, factor: f32) -> Result<Expr, ValidationError>;

    /// Emits `self::pdb.const(score)` (`score` must be finite and `>= 0.0`).
    fn pdb_const(self, score: f32) -> Result<Expr, ValidationError>;

    /// Emits `self::pdb.slop(distance)` for phrase slop.
    fn pdb_slop(self, distance: u32) -> Expr;

    /// Emits `self::<tokenizer>` to override the search-time tokenizer on a query expression.
    fn pdb_tokenize(self, tokenizer: &Tokenizer) -> Result<Expr, ValidationError>;

    /// Emits `self @@@ pdb.more_like_this(id, ...)` where `self` is the indexed unique key column.
    fn pdb_more_like_this_id<V: Into<Value>>(
        self,
        id: V,
        opts: MoreLikeThisOptions,
    ) -> Result<Expr, ValidationError>;

    /// Emits `self @@@ pdb.more_like_this(doc_json, ...)` where `self` is the indexed unique key column.
    fn pdb_more_like_this_doc(
        self,
        doc: &serde_json::Value,
        opts: MoreLikeThisOptions,
    ) -> Result<Expr, ValidationError>;

    /// Emits `(self <-> rhs)` (Euclidean / L2 vector distance).
    ///
    /// Bare `Vec<f32>` / slices cast to `::pdb.vector`; wrap with
    /// [`crate::vector::pgvector_rhs`] or [`crate::vector::PgVector`] for `pgvector` columns.
    ///
    /// # Panics
    ///
    /// Panics if `rhs` is empty, exceeds 16,000 dimensions, or contains NaN/infinity.
    /// Prefer [`Self::try_l2_distance`] at API boundaries.
    fn l2_distance(self, rhs: impl IntoPdbVector) -> Expr;

    /// Emits `(self <=> rhs)` (cosine vector distance).
    ///
    /// Bare `Vec<f32>` / slices cast to `::pdb.vector`; wrap with
    /// [`crate::vector::pgvector_rhs`] or [`crate::vector::PgVector`] for `pgvector` columns.
    ///
    /// # Panics
    ///
    /// Panics if `rhs` is empty, exceeds 16,000 dimensions, or contains NaN/infinity.
    /// Prefer [`Self::try_cosine_distance`] at API boundaries.
    fn cosine_distance(self, rhs: impl IntoPdbVector) -> Expr;

    /// Emits `(self <#> rhs)` (negative inner product vector distance).
    ///
    /// Bare `Vec<f32>` / slices cast to `::pdb.vector`; wrap with
    /// [`crate::vector::pgvector_rhs`] or [`crate::vector::PgVector`] for `pgvector` columns.
    ///
    /// # Panics
    ///
    /// Panics if `rhs` is empty, exceeds 16,000 dimensions, or contains NaN/infinity.
    /// Prefer [`Self::try_inner_product`] at API boundaries.
    fn inner_product(self, rhs: impl IntoPdbVector) -> Expr;

    /// Fallible version of [`Self::l2_distance`] validating vector dimensions and finiteness.
    ///
    /// Preferred over [`Self::l2_distance`] at API boundaries.
    fn try_l2_distance(self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError>;

    /// Fallible version of [`Self::cosine_distance`] validating vector dimensions and finiteness.
    ///
    /// Preferred over [`Self::cosine_distance`] at API boundaries.
    fn try_cosine_distance(self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError>;

    /// Fallible version of [`Self::inner_product`] validating vector dimensions and finiteness.
    ///
    /// Preferred over [`Self::inner_product`] at API boundaries.
    fn try_inner_product(self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError>;
}

impl ParadeDbExpr for Expr {
    fn pdb_search(self, query: impl Into<PdbQuery>) -> Expr {
        pdb_binary(self, OP_SEARCH, query.into().into_expr())
    }

    fn pdb_match_any(self, rhs: impl IntoPdbRhs) -> Expr {
        pdb_binary(self, OP_OR, rhs.into_pdb_rhs())
    }

    fn pdb_match_all(self, rhs: impl IntoPdbRhs) -> Expr {
        pdb_binary(self, OP_AND, rhs.into_pdb_rhs())
    }

    fn pdb_term(self, rhs: impl IntoPdbRhs) -> Expr {
        pdb_binary(self, OP_TERM, rhs.into_pdb_rhs())
    }

    fn pdb_term_set(self, values: impl IntoPdbTermSet) -> Expr {
        self.pdb_search(search::term_set(values))
    }

    fn pdb_phrase(self, rhs: impl IntoPdbRhs) -> Expr {
        pdb_binary(self, OP_PHRASE, rhs.into_pdb_rhs())
    }

    fn pdb_alias(self, alias: &str) -> Result<Expr, ValidationError> {
        apply_alias_cast(self, alias)
    }

    fn pdb_fuzzy(self, distance: u8) -> Result<Expr, ValidationError> {
        apply_fuzzy_cast(self, FuzzyOptions::new(distance))
    }

    fn pdb_fuzzy_with(self, options: FuzzyOptions) -> Result<Expr, ValidationError> {
        apply_fuzzy_cast(self, options)
    }

    fn pdb_boost(self, factor: f32) -> Result<Expr, ValidationError> {
        apply_boost_cast(self, factor)
    }

    fn pdb_const(self, score: f32) -> Result<Expr, ValidationError> {
        apply_const_cast(self, score)
    }

    fn pdb_slop(self, distance: u32) -> Expr {
        apply_slop_cast(self, distance)
    }

    fn pdb_tokenize(self, tokenizer: &Tokenizer) -> Result<Expr, ValidationError> {
        apply_tokenizer_cast(self, tokenizer)
    }

    fn pdb_more_like_this_id<V: Into<Value>>(
        self,
        id: V,
        opts: MoreLikeThisOptions,
    ) -> Result<Expr, ValidationError> {
        Ok(self.pdb_search(search::more_like_this_id(id, opts)?))
    }

    fn pdb_more_like_this_doc(
        self,
        doc: &serde_json::Value,
        opts: MoreLikeThisOptions,
    ) -> Result<Expr, ValidationError> {
        Ok(self.pdb_search(search::more_like_this_doc(doc, opts)?))
    }

    fn l2_distance(self, rhs: impl IntoPdbVector) -> Expr {
        self.try_l2_distance(rhs)
            .expect("invalid ParadeDB vector; use try_l2_distance for fallible input")
    }

    fn cosine_distance(self, rhs: impl IntoPdbVector) -> Expr {
        self.try_cosine_distance(rhs)
            .expect("invalid ParadeDB vector; use try_cosine_distance for fallible input")
    }

    fn inner_product(self, rhs: impl IntoPdbVector) -> Expr {
        self.try_inner_product(rhs)
            .expect("invalid ParadeDB vector; use try_inner_product for fallible input")
    }

    fn try_l2_distance(self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError> {
        vector::distance_expr(self, VectorMetric::L2, rhs)
    }

    fn try_cosine_distance(self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError> {
        vector::distance_expr(self, VectorMetric::Cosine, rhs)
    }

    fn try_inner_product(self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError> {
        vector::distance_expr(self, VectorMetric::InnerProduct, rhs)
    }
}

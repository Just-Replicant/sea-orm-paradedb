//! Bound PostgreSQL range helpers for `pdb.range` and `pdb.range_term`.
//!
//! `sea-query-sqlx` 0.9.1 cannot bind native range values, so these helpers bind the
//! PostgreSQL range literal as text and cast it to an allowlisted range type.
//!
//! ```
//! use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//! use sea_query_paradedb::range::{BoundRange, RangeLimit};
//! use sea_query_paradedb::search;
//!
//! let r = BoundRange::int4(RangeLimit::Inclusive(3), RangeLimit::Inclusive(5)).unwrap();
//! let (sql, _) = Query::select()
//!     .column(Alias::new("id"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("rating")).pdb_search(search::range(r)))
//!     .build(PostgresQueryBuilder);
//! assert!(sql.contains("pdb.range($1::int4range)"));
//! ```

use crate::error::ValidationError;
use crate::query::PdbQuery;
use crate::search::{FN_RANGE, FN_RANGE_TERM, RangeTermRelation};
use sea_query::Expr;
use std::cmp::Ordering;

/// Allowlisted PostgreSQL range types accepted by ParadeDB range queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PgRangeType {
    /// `int4range`
    Int4,
    /// `int8range`
    Int8,
    /// `numrange`
    Numeric,
    /// `daterange`
    Date,
    /// `tsrange`
    Timestamp,
    /// `tstzrange`
    TimestampTz,
}

impl PgRangeType {
    /// Returns the PostgreSQL range type name.
    #[must_use]
    pub const fn sql_type(self) -> &'static str {
        match self {
            Self::Int4 => "int4range",
            Self::Int8 => "int8range",
            Self::Numeric => "numrange",
            Self::Date => "daterange",
            Self::Timestamp => "tsrange",
            Self::TimestampTz => "tstzrange",
        }
    }
}

/// One side of a PostgreSQL range bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeLimit<T> {
    /// Unbounded on this side.
    Unbounded,
    /// Inclusive bound (`[` or `]`).
    Inclusive(T),
    /// Exclusive bound (`(` or `)`).
    Exclusive(T),
}

/// A validated PostgreSQL range literal plus its allowlisted range type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundRange {
    range_type: PgRangeType,
    literal: String,
}

impl BoundRange {
    /// Builds an `int4range` from typed bounds.
    pub fn int4(lower: RangeLimit<i32>, upper: RangeLimit<i32>) -> Result<Self, ValidationError> {
        Self::from_ordered(PgRangeType::Int4, lower, upper, |v| v.to_string(), Ord::cmp)
    }

    /// Builds an `int8range` from typed bounds.
    pub fn int8(lower: RangeLimit<i64>, upper: RangeLimit<i64>) -> Result<Self, ValidationError> {
        Self::from_ordered(PgRangeType::Int8, lower, upper, |v| v.to_string(), Ord::cmp)
    }

    /// Builds a `numrange` from finite `f64` bounds.
    ///
    /// Prefer [`Self::numeric_decimal`] when the bound must keep exact decimal precision.
    pub fn numeric(
        lower: RangeLimit<f64>,
        upper: RangeLimit<f64>,
    ) -> Result<Self, ValidationError> {
        validate_finite_limit(&lower)?;
        validate_finite_limit(&upper)?;
        Self::from_ordered(
            PgRangeType::Numeric,
            lower,
            upper,
            format_numeric_f64,
            |a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal),
        )
    }

    /// Builds a `numrange` from exact decimal string bounds.
    pub fn numeric_decimal<T: AsRef<str>>(
        lower: RangeLimit<T>,
        upper: RangeLimit<T>,
    ) -> Result<Self, ValidationError> {
        Self::from_validated_text(
            PgRangeType::Numeric,
            lower,
            upper,
            validate_numeric_bound,
            compare_numeric_bounds,
            |v| v.to_string(),
        )
    }

    /// Builds a `daterange` from `YYYY-MM-DD` bounds.
    pub fn date<T: AsRef<str>>(
        lower: RangeLimit<T>,
        upper: RangeLimit<T>,
    ) -> Result<Self, ValidationError> {
        Self::from_validated_text(
            PgRangeType::Date,
            lower,
            upper,
            validate_date_bound,
            |a, b| a.cmp(b),
            |v| v.to_string(),
        )
    }

    /// Builds a `tsrange` from timestamp bounds without a time zone.
    pub fn timestamp<T: AsRef<str>>(
        lower: RangeLimit<T>,
        upper: RangeLimit<T>,
    ) -> Result<Self, ValidationError> {
        Self::from_validated_text(
            PgRangeType::Timestamp,
            lower,
            upper,
            validate_timestamp_bound,
            compare_timestamp_bounds,
            normalize_timestamp_bound,
        )
    }

    /// Builds a `tstzrange` from timestamp-with-time-zone bounds.
    pub fn timestamptz<T: AsRef<str>>(
        lower: RangeLimit<T>,
        upper: RangeLimit<T>,
    ) -> Result<Self, ValidationError> {
        Self::from_validated_text(
            PgRangeType::TimestampTz,
            lower,
            upper,
            validate_timestamptz_bound,
            compare_timestamptz_bounds,
            normalize_timestamptz_bound,
        )
    }

    /// Returns the allowlisted range type.
    #[must_use]
    pub const fn range_type(&self) -> PgRangeType {
        self.range_type
    }

    /// Returns the PostgreSQL range literal (`[3,5]`, `(,10]`, ...).
    #[must_use]
    pub fn literal(&self) -> &str {
        &self.literal
    }

    fn from_ordered<T, F, C>(
        range_type: PgRangeType,
        lower: RangeLimit<T>,
        upper: RangeLimit<T>,
        format: F,
        cmp: C,
    ) -> Result<Self, ValidationError>
    where
        T: Clone,
        F: Fn(&T) -> String,
        C: Fn(&T, &T) -> Ordering,
    {
        if let (Some(lo), Some(hi)) = (limit_value(&lower), limit_value(&upper)) {
            reject_inverted_or_empty(&lower, &upper, cmp(lo, hi))?;
        }
        Ok(Self {
            range_type,
            literal: format_range_literal(&lower, &upper, format),
        })
    }

    fn from_validated_text<T, V, C, N>(
        range_type: PgRangeType,
        lower: RangeLimit<T>,
        upper: RangeLimit<T>,
        validate: V,
        cmp: C,
        normalize: N,
    ) -> Result<Self, ValidationError>
    where
        T: AsRef<str>,
        V: Fn(&str) -> Result<(), ValidationError>,
        C: Fn(&str, &str) -> Ordering,
        N: Fn(&str) -> String,
    {
        if let Some(lo) = limit_value(&lower) {
            validate(lo.as_ref())?;
        }
        if let Some(hi) = limit_value(&upper) {
            validate(hi.as_ref())?;
        }
        if let (Some(lo), Some(hi)) = (limit_value(&lower), limit_value(&upper)) {
            reject_inverted_or_empty(&lower, &upper, cmp(lo.as_ref(), hi.as_ref()))?;
        }
        Ok(Self {
            range_type,
            literal: format_range_literal(&lower, &upper, |v| {
                quote_range_bound(&normalize(v.as_ref()))
            }),
        })
    }
}

/// Builds `pdb.range($1::<range_type>)` from a bound range literal.
///
/// Alias of [`crate::search::range`].
#[must_use]
pub fn range_bound(range: BoundRange) -> PdbQuery {
    PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_RANGE}($1::{})", range.range_type.sql_type()),
        [Expr::val(range.literal)],
    ))
}

/// Builds `pdb.range_term($1::<range_type>, '<relation>')` from a bound range literal.
///
/// Alias of [`crate::search::range_term`]. The relation is an allowlisted enum
/// literal so PostgreSQL can coerce it to `pdb.rangerelation` /
/// `paradedb.rangerelation`.
#[must_use]
pub fn range_term_bound(range: BoundRange, relation: RangeTermRelation) -> PdbQuery {
    PdbQuery::from_expr(Expr::cust_with_exprs(
        format!(
            "{FN_RANGE_TERM}($1::{}, '{}')",
            range.range_type.sql_type(),
            relation.as_str()
        ),
        [Expr::val(range.literal)],
    ))
}

fn limit_value<T>(limit: &RangeLimit<T>) -> Option<&T> {
    match limit {
        RangeLimit::Unbounded => None,
        RangeLimit::Inclusive(v) | RangeLimit::Exclusive(v) => Some(v),
    }
}

fn is_exclusive<T>(limit: &RangeLimit<T>) -> bool {
    matches!(limit, RangeLimit::Exclusive(_))
}

fn reject_inverted_or_empty<T>(
    lower: &RangeLimit<T>,
    upper: &RangeLimit<T>,
    ordering: Ordering,
) -> Result<(), ValidationError> {
    match ordering {
        Ordering::Greater => Err(ValidationError::InvalidRange(
            "lower bound must be <= upper bound".to_string(),
        )),
        Ordering::Equal if is_exclusive(lower) || is_exclusive(upper) => {
            Err(ValidationError::InvalidRange(
                "range is empty because equal bounds are exclusive".to_string(),
            ))
        }
        Ordering::Equal | Ordering::Less => Ok(()),
    }
}

fn format_range_literal<T, F>(lower: &RangeLimit<T>, upper: &RangeLimit<T>, format: F) -> String
where
    F: Fn(&T) -> String,
{
    let (open, lo) = match lower {
        RangeLimit::Unbounded => ('[', String::new()),
        RangeLimit::Inclusive(v) => ('[', format(v)),
        RangeLimit::Exclusive(v) => ('(', format(v)),
    };
    let (hi, close) = match upper {
        RangeLimit::Unbounded => (String::new(), ']'),
        RangeLimit::Inclusive(v) => (format(v), ']'),
        RangeLimit::Exclusive(v) => (format(v), ')'),
    };
    format!("{open}{lo},{hi}{close}")
}

fn quote_range_bound(value: &str) -> String {
    if value.is_empty()
        || value.chars().any(|c| {
            c == ','
                || c == '"'
                || c == '['
                || c == ']'
                || c == '('
                || c == ')'
                || c == '\\'
                || c.is_whitespace()
        })
    {
        format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        value.to_string()
    }
}

fn validate_finite_limit(limit: &RangeLimit<f64>) -> Result<(), ValidationError> {
    if let Some(v) = limit_value(limit)
        && !v.is_finite()
    {
        return Err(ValidationError::InvalidRange(
            "numeric range bounds must be finite".to_string(),
        ));
    }
    Ok(())
}

fn format_numeric_f64(value: &f64) -> String {
    if *value == 0.0 {
        "0".to_string()
    } else {
        value.to_string()
    }
}

fn validate_numeric_bound(value: &str) -> Result<(), ValidationError> {
    parse_numeric_bound(value).map(|_| ())
}

fn compare_numeric_bounds(left: &str, right: &str) -> Ordering {
    let left = parse_numeric_bound(left).expect("numeric bounds are validated before compare");
    let right = parse_numeric_bound(right).expect("numeric bounds are validated before compare");
    left.cmp_decimal(&right)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DecimalBound {
    negative: bool,
    integer: String,
    fraction: String,
}

impl DecimalBound {
    fn cmp_decimal(&self, other: &Self) -> Ordering {
        match (self.is_zero(), other.is_zero()) {
            (true, true) => Ordering::Equal,
            _ => match (self.negative, other.negative) {
                (true, false) => Ordering::Less,
                (false, true) => Ordering::Greater,
                (false, false) => self.cmp_magnitude(other),
                (true, true) => other.cmp_magnitude(self),
            },
        }
    }

    fn is_zero(&self) -> bool {
        self.integer.chars().all(|c| c == '0') && self.fraction.chars().all(|c| c == '0')
    }

    fn cmp_magnitude(&self, other: &Self) -> Ordering {
        match self.integer.len().cmp(&other.integer.len()) {
            Ordering::Equal => match self.integer.cmp(&other.integer) {
                Ordering::Equal => {
                    let width = self.fraction.len().max(other.fraction.len());
                    let left = format!("{:0<width$}", self.fraction, width = width);
                    let right = format!("{:0<width$}", other.fraction, width = width);
                    left.cmp(&right)
                }
                ordering => ordering,
            },
            ordering => ordering,
        }
    }
}

fn parse_numeric_bound(value: &str) -> Result<DecimalBound, ValidationError> {
    let invalid = || {
        ValidationError::InvalidRange(format!("numeric bound {value:?} must be a finite decimal"))
    };
    if value.is_empty() {
        return Err(invalid());
    }
    let (negative, rest) = match value.as_bytes()[0] {
        b'+' => (false, &value[1..]),
        b'-' => (true, &value[1..]),
        _ => (false, value),
    };
    if rest.is_empty() {
        return Err(invalid());
    }
    let (integer, fraction) = match rest.split_once('.') {
        Some((integer, fraction)) => (integer, fraction),
        None => (rest, ""),
    };
    if integer.is_empty()
        || !integer.bytes().all(|b| b.is_ascii_digit())
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || (rest.contains('.') && fraction.is_empty())
    {
        return Err(invalid());
    }
    let integer = integer.trim_start_matches('0');
    Ok(DecimalBound {
        negative,
        integer: if integer.is_empty() {
            "0".to_string()
        } else {
            integer.to_string()
        },
        fraction: fraction.trim_end_matches('0').to_string(),
    })
}

fn validate_date_bound(value: &str) -> Result<(), ValidationError> {
    parse_date(value).map(|_| ())
}

fn parse_date(value: &str) -> Result<(i32, u32, u32), ValidationError> {
    if !value.is_ascii() {
        return Err(ValidationError::InvalidRange(format!(
            "date bound {value:?} must use YYYY-MM-DD"
        )));
    }
    let bytes = value.as_bytes();
    let shaped = bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit);
    if !shaped {
        return Err(ValidationError::InvalidRange(format!(
            "date bound {value:?} must use YYYY-MM-DD"
        )));
    }
    let year: i32 = value[0..4].parse().unwrap_or(0);
    let month: u32 = value[5..7].parse().unwrap_or(0);
    let day: u32 = value[8..10].parse().unwrap_or(0);
    if year == 0 || !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return Err(ValidationError::InvalidRange(format!(
            "date bound {value:?} is not a valid calendar date"
        )));
    }
    Ok((year, month, day))
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn validate_timestamp_bound(value: &str) -> Result<(), ValidationError> {
    parse_timestamp(value, false).map(|_| ())
}

fn validate_timestamptz_bound(value: &str) -> Result<(), ValidationError> {
    parse_timestamp(value, true).map(|_| ())
}

fn compare_timestamp_bounds(left: &str, right: &str) -> Ordering {
    parse_timestamp(left, false)
        .expect("timestamp bounds are validated before compare")
        .cmp_local(
            &parse_timestamp(right, false).expect("timestamp bounds are validated before compare"),
        )
}

fn compare_timestamptz_bounds(left: &str, right: &str) -> Ordering {
    parse_timestamp(left, true)
        .expect("timestamptz bounds are validated before compare")
        .cmp_utc(
            &parse_timestamp(right, true).expect("timestamptz bounds are validated before compare"),
        )
}

fn normalize_timestamp_bound(value: &str) -> String {
    parse_timestamp(value, false)
        .expect("timestamp bounds are validated before normalize")
        .render(false)
}

fn normalize_timestamptz_bound(value: &str) -> String {
    parse_timestamp(value, true)
        .expect("timestamptz bounds are validated before normalize")
        .render(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TimestampBound {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    fraction: String,
    offset_minutes: Option<i32>,
}

impl TimestampBound {
    fn cmp_local(&self, other: &Self) -> Ordering {
        (
            self.year,
            self.month,
            self.day,
            self.hour,
            self.minute,
            self.second,
            padded_fraction(&self.fraction),
        )
            .cmp(&(
                other.year,
                other.month,
                other.day,
                other.hour,
                other.minute,
                other.second,
                padded_fraction(&other.fraction),
            ))
    }

    fn cmp_utc(&self, other: &Self) -> Ordering {
        self.utc_key().cmp(&other.utc_key())
    }

    fn utc_key(&self) -> (i32, u32, u32, i64) {
        // year, month, day, micros-from-midnight
        let offset = self.offset_minutes.unwrap_or(0);
        let minutes = (self.hour as i32) * 60 + self.minute as i32 - offset;
        let mut day_shift = 0;
        let mut minute_of_day = minutes;
        if minute_of_day < 0 {
            minute_of_day += 24 * 60;
            day_shift = -1;
        } else if minute_of_day >= 24 * 60 {
            minute_of_day -= 24 * 60;
            day_shift = 1;
        }
        let (year, month, day) = shift_date(self.year, self.month, self.day, day_shift);
        let seconds = i64::from(minute_of_day) * 60 + i64::from(self.second);
        let micros = i64::from(padded_fraction(&self.fraction));
        (year, month, day, seconds * 1_000_000 + micros)
    }

    fn render(&self, with_offset: bool) -> String {
        let mut out = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        );
        if !self.fraction.is_empty() {
            out.push('.');
            out.push_str(&self.fraction);
        }
        if with_offset {
            let offset = self.offset_minutes.unwrap_or(0);
            let sign = if offset < 0 { '-' } else { '+' };
            let abs = offset.abs();
            out.push_str(&format!("{sign}{:02}:{:02}", abs / 60, abs % 60));
        }
        out
    }
}

fn padded_fraction(fraction: &str) -> i32 {
    let mut digits = fraction.to_string();
    while digits.len() < 6 {
        digits.push('0');
    }
    digits.parse().unwrap_or(0)
}

fn shift_date(year: i32, month: u32, day: u32, delta: i32) -> (i32, u32, u32) {
    if delta == 0 {
        return (year, month, day);
    }
    if delta > 0 {
        let dim = days_in_month(year, month);
        if day < dim {
            (year, month, day + 1)
        } else if month < 12 {
            (year, month + 1, 1)
        } else {
            (year + 1, 1, 1)
        }
    } else if day > 1 {
        (year, month, day - 1)
    } else if month > 1 {
        let prev = month - 1;
        (year, prev, days_in_month(year, prev))
    } else {
        (year - 1, 12, 31)
    }
}

fn parse_timestamp(value: &str, require_tz: bool) -> Result<TimestampBound, ValidationError> {
    let invalid =
        |reason: &str| ValidationError::InvalidRange(format!("timestamp bound {value:?} {reason}"));
    if !value.is_ascii() || value.len() < 19 {
        return Err(invalid("must use YYYY-MM-DD HH:MM:SS"));
    }
    let (year, month, day) = parse_date(&value[0..10])
        .map_err(|_| invalid("must start with a valid YYYY-MM-DD date"))?;
    let sep = value.as_bytes()[10];
    if sep != b' ' && sep != b'T' {
        return Err(invalid("must separate date and time with a space or T"));
    }
    let rest = &value[11..];
    if rest.len() < 8 || rest.as_bytes()[2] != b':' || rest.as_bytes()[5] != b':' {
        return Err(invalid("must use HH:MM:SS"));
    }
    let hour = parse_time_part(&rest[0..2]).ok_or_else(|| invalid("has an invalid hour"))?;
    let minute = parse_time_part(&rest[3..5]).ok_or_else(|| invalid("has an invalid minute"))?;
    let second = parse_time_part(&rest[6..8]).ok_or_else(|| invalid("has an invalid second"))?;
    if hour > 23 || minute > 59 || second > 60 {
        return Err(invalid("has an out-of-range time"));
    }
    let mut idx = 8;
    let mut fraction = String::new();
    if rest.as_bytes().get(idx) == Some(&b'.') {
        idx += 1;
        let start = idx;
        while rest.as_bytes().get(idx).is_some_and(u8::is_ascii_digit) {
            idx += 1;
        }
        fraction = rest[start..idx].to_string();
        if fraction.is_empty() || fraction.len() > 6 {
            return Err(invalid("fractional seconds must use 1..=6 digits"));
        }
    }
    let tz = &rest[idx..];
    let offset_minutes = if tz.is_empty() {
        if require_tz {
            return Err(invalid("must include a time zone offset"));
        }
        None
    } else {
        if !require_tz {
            return Err(invalid("must not include a time zone offset"));
        }
        Some(parse_offset(tz).ok_or_else(|| invalid("has an invalid time zone offset"))?)
    };
    Ok(TimestampBound {
        year,
        month,
        day,
        hour,
        minute,
        second,
        fraction,
        offset_minutes,
    })
}

fn parse_time_part(value: &str) -> Option<u32> {
    if value.len() == 2 && value.bytes().all(|b| b.is_ascii_digit()) {
        value.parse().ok()
    } else {
        None
    }
}

fn parse_offset(value: &str) -> Option<i32> {
    if value == "Z" || value == "z" {
        return Some(0);
    }
    let (sign, rest) = match value.as_bytes().first()? {
        b'+' => (1, &value[1..]),
        b'-' => (-1, &value[1..]),
        _ => return None,
    };
    let (hour, minute) = if rest.len() == 2 {
        (parse_time_part(rest)?, 0)
    } else if rest.len() == 4 && rest.bytes().all(|b| b.is_ascii_digit()) {
        (parse_time_part(&rest[0..2])?, parse_time_part(&rest[2..4])?)
    } else if rest.len() == 5 && rest.as_bytes()[2] == b':' {
        (parse_time_part(&rest[0..2])?, parse_time_part(&rest[3..5])?)
    } else {
        return None;
    };
    if hour > 15 || minute > 59 {
        return None;
    }
    Some(sign * ((hour as i32) * 60 + minute as i32))
}

/// Builds a native `sea_query::Value::Range` expression for `int4range` when the
/// `native-range` feature (`sea-query/postgres-range`) is enabled.
///
/// Uses `PostgresQueryBuilder` natively without casting text. Keep [`BoundRange`]
/// for `sqlx` execution until `sea-query-sqlx` supports binding `Value::Range`.
#[cfg(feature = "native-range")]
pub fn native_int4_range_expr(
    lower: RangeLimit<i32>,
    upper: RangeLimit<i32>,
) -> Result<Expr, ValidationError> {
    let _validated = BoundRange::int4(lower.clone(), upper.clone())?;
    let range = sea_query_postgres_types::range::RangeType::Int4Range(
        to_sq_bound(lower),
        to_sq_bound(upper),
    );
    Ok(Expr::cust_with_exprs(
        "$1::int4range",
        [Expr::val(range.to_string())],
    ))
}

/// Builds a native `sea_query::Value::Range` expression for `int8range` when the
/// `native-range` feature (`sea-query/postgres-range`) is enabled.
#[cfg(feature = "native-range")]
pub fn native_int8_range_expr(
    lower: RangeLimit<i64>,
    upper: RangeLimit<i64>,
) -> Result<Expr, ValidationError> {
    let _validated = BoundRange::int8(lower.clone(), upper.clone())?;
    let range = sea_query_postgres_types::range::RangeType::Int8Range(
        to_sq_bound(lower),
        to_sq_bound(upper),
    );
    Ok(Expr::cust_with_exprs(
        "$1::int8range",
        [Expr::val(range.to_string())],
    ))
}

/// Builds a native `pdb.range($1)` query using `sea_query::Value::Range` when
/// the `native-range` feature is enabled.
#[cfg(feature = "native-range")]
pub fn native_int4_range(
    lower: RangeLimit<i32>,
    upper: RangeLimit<i32>,
) -> Result<PdbQuery, ValidationError> {
    let expr = native_int4_range_expr(lower, upper)?;
    Ok(PdbQuery::from_expr(Expr::cust_with_exprs(
        format!("{FN_RANGE}($1)"),
        [expr],
    )))
}

#[cfg(feature = "native-range")]
fn to_sq_bound<T: Clone + std::fmt::Display>(
    limit: RangeLimit<T>,
) -> sea_query_postgres_types::range::RangeBound<T> {
    match limit {
        RangeLimit::Unbounded => sea_query_postgres_types::range::RangeBound::Unbounded,
        RangeLimit::Inclusive(v) => sea_query_postgres_types::range::RangeBound::Inclusive(v),
        RangeLimit::Exclusive(v) => sea_query_postgres_types::range::RangeBound::Exclusive(v),
    }
}

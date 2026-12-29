//! Typed Elasticsearch-compatible JSON aggregations (`pdb.agg`), window facets
//! (`pdb.agg(...) OVER ()`), and grouped cross-group facets
//! (`pdb.combine_agg(pdb.agg(...)) OVER ()`).
//!
//! # Examples
//!
//! ```
//! use sea_query::{Alias, Expr, Order, PostgresQueryBuilder, Query};
//! use sea_query_paradedb::agg::{self, Agg, AggregateVisibility};
//! use sea_query_paradedb::expr::ParadeDbExpr;
//!
//! let visibility = AggregateVisibility::Transaction;
//! let count_facet = agg::agg(Agg::filter_all(), visibility).over();
//! let terms_facet = agg::agg(Agg::terms("category").size(10), visibility).over();
//!
//! let (sql, values) = Query::select()
//!     .column(Alias::new("id"))
//!     .expr_as(count_facet, Alias::new("total_count"))
//!     .expr_as(terms_facet, Alias::new("category_facets"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("category")).pdb_term("electronics"))
//!     .order_by(Alias::new("rating"), Order::Desc)
//!     .limit(10)
//!     .build(PostgresQueryBuilder);
//!
//! assert!(sql.contains("pdb.agg("));
//! assert!(sql.contains("OVER ()"));
//! assert_eq!(values.0.len(), 2);
//! ```

use std::fmt;

use sea_query::{Expr, PostgresQueryBuilder, SelectStatement};
use serde_json::{Map, Value as JsonValue, json};

use crate::error::ValidationError;
use crate::tokenizer::quote_sql_string;

/// ParadeDB JSON aggregation function name (`pdb.agg`).
pub const FN_AGG: &str = "pdb.agg";

/// ParadeDB grouped facet combiner function name (`pdb.combine_agg`).
pub const FN_COMBINE_AGG: &str = "pdb.combine_agg";

/// Visibility mode for `pdb.agg`.
///
/// Every `pdb.agg` call in a single SQL query must use the same visibility mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum AggregateVisibility {
    /// Check MVCC transaction visibility (default; matches vanilla PostgreSQL).
    #[default]
    Transaction,
    /// Skip MVCC visibility checks and aggregate raw index data (faster, approximate).
    Raw,
    /// Check MVCC visibility only when estimated matching rows are below
    /// `paradedb.visibility_threshold`.
    Threshold,
}

impl AggregateVisibility {
    /// Returns the ParadeDB SQL string literal for this visibility mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Transaction => "transaction",
            Self::Raw => "raw",
            Self::Threshold => "threshold",
        }
    }
}

impl fmt::Display for AggregateVisibility {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Sort direction used inside `terms` and `top_hits` aggregation specs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AggOrder {
    /// Ascending order (`"asc"`).
    Asc,
    /// Descending order (`"desc"`).
    Desc,
}

impl AggOrder {
    /// Returns the Elasticsearch-compatible JSON order string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }
}

/// Typed Elasticsearch-compatible JSON aggregation specification for `pdb.agg`.
///
/// Use the constructors on `Agg` (`filter_all`, `terms`, `range`, `histogram`,
/// `date_histogram`, `avg`, `sum`, `min`, `max`, `count` / `value_count`, `stats`,
/// `percentiles`, `cardinality`, `top_hits`, or `raw`) and chain `.agg(name, sub)`
/// for nested sub-aggregations.
#[derive(Debug, Clone, PartialEq)]
pub struct Agg {
    spec: Result<Map<String, JsonValue>, ValidationError>,
    sub_aggs: Vec<(String, Agg)>,
}

impl Agg {
    fn from_map(map: Map<String, JsonValue>) -> Self {
        Self {
            spec: Ok(map),
            sub_aggs: Vec::new(),
        }
    }

    fn invalid(msg: impl Into<String>) -> Self {
        Self {
            spec: Err(ValidationError::InvalidAggSpec(msg.into())),
            sub_aggs: Vec::new(),
        }
    }

    /// Cheap row count aggregation: `{"filter": "*"}`.
    ///
    /// Counts matching documents without opening columnar field data.
    /// Note: `pdb.combine_agg` does not support `filter` JSON aggregates;
    /// use [`Agg::value_count`] on a non-null scalar field in `GROUP BY` queries.
    #[must_use]
    pub fn filter_all() -> Self {
        let mut map = Map::new();
        map.insert("filter".to_owned(), JsonValue::String("*".to_owned()));
        Self::from_map(map)
    }

    /// Bucket aggregation over distinct finalized terms of a `literal` / `literal_normalized`
    /// or columnar scalar/JSON field.
    #[must_use]
    pub fn terms(field: impl Into<String>) -> TermsAgg {
        TermsAgg {
            field: field.into(),
            size: None,
            min_doc_count: None,
            missing: None,
            order: None,
            sub_aggs: Vec::new(),
        }
    }

    /// Numeric range bucket aggregation over `field`.
    #[must_use]
    pub fn range(field: impl Into<String>) -> RangeAgg {
        RangeAgg {
            field: field.into(),
            ranges: Vec::new(),
            keyed: None,
            sub_aggs: Vec::new(),
        }
    }

    /// Fixed-width numeric histogram aggregation over `field`.
    #[must_use]
    pub fn histogram(field: impl Into<String>, interval: f64) -> HistogramAgg {
        HistogramAgg {
            field: field.into(),
            interval,
            min_doc_count: None,
            offset: None,
            extended_bounds: None,
            hard_bounds: None,
            keyed: None,
            sub_aggs: Vec::new(),
        }
    }

    /// Date histogram aggregation over `field` using a fixed interval (e.g. `"1d"`, `"1h"`).
    #[must_use]
    pub fn date_histogram(
        field: impl Into<String>,
        fixed_interval: impl Into<String>,
    ) -> DateHistogramAgg {
        DateHistogramAgg {
            field: field.into(),
            fixed_interval: Some(fixed_interval.into()),
            calendar_interval: None,
            min_doc_count: None,
            offset: None,
            time_zone: None,
            keyed: None,
            sub_aggs: Vec::new(),
        }
    }

    /// Date histogram aggregation over `field` using a calendar interval (e.g. `"month"`, `"week"`).
    #[must_use]
    pub fn date_histogram_calendar(
        field: impl Into<String>,
        calendar_interval: impl Into<String>,
    ) -> DateHistogramAgg {
        DateHistogramAgg {
            field: field.into(),
            fixed_interval: None,
            calendar_interval: Some(calendar_interval.into()),
            min_doc_count: None,
            offset: None,
            time_zone: None,
            keyed: None,
            sub_aggs: Vec::new(),
        }
    }

    /// Average metric aggregation: `{"avg": {"field": field}}`.
    #[must_use]
    pub fn avg(field: impl Into<String>) -> Self {
        Self::simple_metric("avg", field.into())
    }

    /// Sum metric aggregation: `{"sum": {"field": field}}`.
    #[must_use]
    pub fn sum(field: impl Into<String>) -> Self {
        Self::simple_metric("sum", field.into())
    }

    /// Minimum metric aggregation: `{"min": {"field": field}}`.
    #[must_use]
    pub fn min(field: impl Into<String>) -> Self {
        Self::simple_metric("min", field.into())
    }

    /// Maximum metric aggregation: `{"max": {"field": field}}`.
    #[must_use]
    pub fn max(field: impl Into<String>) -> Self {
        Self::simple_metric("max", field.into())
    }

    /// Non-null field value count aggregation: `{"value_count": {"field": field}}`.
    ///
    /// Alias of [`Agg::value_count`]. Valid inside `pdb.combine_agg`.
    #[must_use]
    pub fn count(field: impl Into<String>) -> Self {
        Self::value_count(field)
    }

    /// Non-null field value count aggregation: `{"value_count": {"field": field}}`.
    #[must_use]
    pub fn value_count(field: impl Into<String>) -> Self {
        Self::simple_metric("value_count", field.into())
    }

    /// Summary statistics metric aggregation: `{"stats": {"field": field}}`.
    #[must_use]
    pub fn stats(field: impl Into<String>) -> Self {
        Self::simple_metric("stats", field.into())
    }

    /// Percentiles metric aggregation over `field`.
    #[must_use]
    pub fn percentiles(field: impl Into<String>) -> PercentilesAgg {
        PercentilesAgg {
            field: field.into(),
            percents: Vec::new(),
            keyed: None,
        }
    }

    /// Approximate distinct-value cardinality metric aggregation over `field`.
    #[must_use]
    pub fn cardinality(field: impl Into<String>) -> CardinalityAgg {
        CardinalityAgg {
            field: field.into(),
            precision_threshold: None,
            missing: None,
        }
    }

    /// Top-hits metric aggregation returning the top matching documents per bucket.
    #[must_use]
    pub fn top_hits() -> TopHitsAgg {
        TopHitsAgg {
            size: None,
            from: None,
            sort: Vec::new(),
            docvalue_fields: Vec::new(),
        }
    }

    /// Wraps an arbitrary JSON object aggregation specification.
    ///
    /// Non-object or empty JSON values fail validation when rendered.
    #[must_use]
    pub fn raw(value: JsonValue) -> Self {
        match value {
            JsonValue::Object(map) if !map.is_empty() => Self::from_map(map),
            JsonValue::Object(_) => Self::invalid("raw aggregation JSON object must not be empty"),
            _ => Self::invalid("raw aggregation specification must be a JSON object"),
        }
    }

    fn simple_metric(kind: &str, field: String) -> Self {
        if let Err(err) = validate_agg_field(&field) {
            return Self {
                spec: Err(err),
                sub_aggs: Vec::new(),
            };
        }
        let mut map = Map::new();
        map.insert(kind.to_owned(), json!({ "field": field }));
        Self::from_map(map)
    }

    /// Attaches a named nested sub-aggregation (`"aggs": { name: sub }`).
    #[must_use]
    pub fn agg(mut self, name: impl Into<String>, sub: impl Into<Agg>) -> Self {
        self.sub_aggs.push((name.into(), sub.into()));
        self
    }

    /// Alias for [`Self::agg`].
    #[must_use]
    pub fn sub_agg(self, name: impl Into<String>, sub: impl Into<Agg>) -> Self {
        self.agg(name, sub)
    }

    /// Returns `true` if this specification uses a top-level `filter` JSON aggregate
    /// (unsupported inside `pdb.combine_agg`).
    #[must_use]
    pub fn uses_filter_agg(&self) -> bool {
        match &self.spec {
            Ok(map) => map.contains_key("filter") || map.contains_key("filters"),
            Err(_) => false,
        }
    }

    /// Validates this aggregation and any nested sub-aggregations.
    pub fn validate(&self) -> Result<(), ValidationError> {
        let _ = self.to_json()?;
        Ok(())
    }

    /// Converts this aggregation specification into a validated `serde_json::Value`.
    pub fn to_json(&self) -> Result<JsonValue, ValidationError> {
        let mut map = self.spec.clone()?;
        if !self.sub_aggs.is_empty() {
            let mut aggs_map = match map.remove("aggs") {
                Some(JsonValue::Object(existing)) => existing,
                Some(_) => {
                    return Err(ValidationError::InvalidAggSpec(
                        "existing \"aggs\" field must be a JSON object".into(),
                    ));
                }
                None => Map::new(),
            };
            for (name, sub) in &self.sub_aggs {
                if name.trim().is_empty() {
                    return Err(ValidationError::InvalidAggSpec(
                        "sub-aggregation name must not be empty".into(),
                    ));
                }
                aggs_map.insert(name.clone(), sub.to_json()?);
            }
            map.insert("aggs".to_owned(), JsonValue::Object(aggs_map));
        }
        Ok(JsonValue::Object(map))
    }

    /// Serializes this aggregation specification into compact JSON after validation.
    pub fn to_json_string(&self) -> Result<String, ValidationError> {
        let value = self.to_json()?;
        serde_json::to_string(&value)
            .map_err(|err| ValidationError::InvalidAggSpec(err.to_string()))
    }
}

/// Builder for a `terms` bucket aggregation.
#[derive(Debug, Clone, PartialEq)]
pub struct TermsAgg {
    field: String,
    size: Option<u32>,
    min_doc_count: Option<u64>,
    missing: Option<JsonValue>,
    order: Option<(String, AggOrder)>,
    sub_aggs: Vec<(String, Agg)>,
}

impl TermsAgg {
    /// Sets the maximum number of term buckets returned.
    #[must_use]
    pub const fn size(mut self, size: u32) -> Self {
        self.size = Some(size);
        self
    }

    /// Sets the minimum document count required for a bucket to be returned.
    #[must_use]
    pub const fn min_doc_count(mut self, count: u64) -> Self {
        self.min_doc_count = Some(count);
        self
    }

    /// Sets the fallback value for documents missing this field.
    #[must_use]
    pub fn missing(mut self, value: impl Into<JsonValue>) -> Self {
        self.missing = Some(value.into());
        self
    }

    /// Orders term buckets by `key` (`"_count"`, `"_key"`, or a sub-aggregation path).
    #[must_use]
    pub fn order(mut self, key: impl Into<String>, dir: AggOrder) -> Self {
        self.order = Some((key.into(), dir));
        self
    }

    /// Orders term buckets by document count (`"_count"`).
    #[must_use]
    pub fn order_by_count(self, dir: AggOrder) -> Self {
        self.order("_count", dir)
    }

    /// Orders term buckets by bucket key (`"_key"`).
    #[must_use]
    pub fn order_by_key(self, dir: AggOrder) -> Self {
        self.order("_key", dir)
    }

    /// Attaches a nested sub-aggregation.
    #[must_use]
    pub fn agg(mut self, name: impl Into<String>, sub: impl Into<Agg>) -> Self {
        self.sub_aggs.push((name.into(), sub.into()));
        self
    }
}

impl From<TermsAgg> for Agg {
    fn from(builder: TermsAgg) -> Self {
        if let Err(err) = validate_agg_field(&builder.field) {
            return Agg {
                spec: Err(err),
                sub_aggs: builder.sub_aggs,
            };
        }
        if builder.size == Some(0) {
            return Agg {
                spec: Err(ValidationError::InvalidAggSpec(
                    "terms aggregation size must be >= 1".into(),
                )),
                sub_aggs: builder.sub_aggs,
            };
        }
        let mut inner = Map::new();
        inner.insert("field".to_owned(), JsonValue::String(builder.field));
        if let Some(size) = builder.size {
            inner.insert("size".to_owned(), json!(size));
        }
        if let Some(min_doc_count) = builder.min_doc_count {
            inner.insert("min_doc_count".to_owned(), json!(min_doc_count));
        }
        if let Some(missing) = builder.missing {
            inner.insert("missing".to_owned(), missing);
        }
        if let Some((order_key, dir)) = builder.order {
            if order_key.trim().is_empty() {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(
                        "terms aggregation order key must not be empty".into(),
                    )),
                    sub_aggs: builder.sub_aggs,
                };
            }
            let mut order_map = Map::new();
            order_map.insert(order_key, JsonValue::String(dir.as_str().to_owned()));
            inner.insert("order".to_owned(), JsonValue::Object(order_map));
        }
        let mut map = Map::new();
        map.insert("terms".to_owned(), JsonValue::Object(inner));
        Agg {
            spec: Ok(map),
            sub_aggs: builder.sub_aggs,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RangeBucket {
    key: Option<String>,
    from: Option<f64>,
    to: Option<f64>,
}

/// Builder for a numeric `range` bucket aggregation.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeAgg {
    field: String,
    ranges: Vec<RangeBucket>,
    keyed: Option<bool>,
    sub_aggs: Vec<(String, Agg)>,
}

impl RangeAgg {
    /// Adds an unnamed `[from, to)` numeric range bucket.
    #[must_use]
    pub fn bucket(mut self, from: Option<f64>, to: Option<f64>) -> Self {
        self.ranges.push(RangeBucket {
            key: None,
            from,
            to,
        });
        self
    }

    /// Adds a named `[from, to)` numeric range bucket.
    #[must_use]
    pub fn named_bucket(
        mut self,
        key: impl Into<String>,
        from: Option<f64>,
        to: Option<f64>,
    ) -> Self {
        self.ranges.push(RangeBucket {
            key: Some(key.into()),
            from,
            to,
        });
        self
    }

    /// Sets whether buckets are returned keyed by name (`"keyed": true`).
    #[must_use]
    pub const fn keyed(mut self, keyed: bool) -> Self {
        self.keyed = Some(keyed);
        self
    }

    /// Attaches a nested sub-aggregation.
    #[must_use]
    pub fn agg(mut self, name: impl Into<String>, sub: impl Into<Agg>) -> Self {
        self.sub_aggs.push((name.into(), sub.into()));
        self
    }
}

impl From<RangeAgg> for Agg {
    fn from(builder: RangeAgg) -> Self {
        if let Err(err) = validate_agg_field(&builder.field) {
            return Agg {
                spec: Err(err),
                sub_aggs: builder.sub_aggs,
            };
        }
        if builder.ranges.is_empty() {
            return Agg {
                spec: Err(ValidationError::InvalidAggSpec(
                    "range aggregation requires at least one bucket".into(),
                )),
                sub_aggs: builder.sub_aggs,
            };
        }
        let mut rendered = Vec::with_capacity(builder.ranges.len());
        for b in builder.ranges {
            if b.from.is_none() && b.to.is_none() {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(
                        "range bucket must specify at least one of `from` or `to`".into(),
                    )),
                    sub_aggs: builder.sub_aggs,
                };
            }
            if let Some(f) = b.from
                && !f.is_finite()
            {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(
                        "range bucket `from` must be finite".into(),
                    )),
                    sub_aggs: builder.sub_aggs,
                };
            }
            if let Some(t) = b.to
                && !t.is_finite()
            {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(
                        "range bucket `to` must be finite".into(),
                    )),
                    sub_aggs: builder.sub_aggs,
                };
            }
            if let (Some(f), Some(t)) = (b.from, b.to)
                && t < f
            {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(format!(
                        "range bucket `to` ({t}) must be >= `from` ({f})"
                    ))),
                    sub_aggs: builder.sub_aggs,
                };
            }
            let mut obj = Map::new();
            if let Some(key) = b.key {
                if key.trim().is_empty() {
                    return Agg {
                        spec: Err(ValidationError::InvalidAggSpec(
                            "range bucket key must not be empty".into(),
                        )),
                        sub_aggs: builder.sub_aggs,
                    };
                }
                obj.insert("key".to_owned(), JsonValue::String(key));
            }
            if let Some(f) = b.from {
                obj.insert("from".to_owned(), json!(f));
            }
            if let Some(t) = b.to {
                obj.insert("to".to_owned(), json!(t));
            }
            rendered.push(JsonValue::Object(obj));
        }

        let mut inner = Map::new();
        inner.insert("field".to_owned(), JsonValue::String(builder.field));
        inner.insert("ranges".to_owned(), JsonValue::Array(rendered));
        if let Some(keyed) = builder.keyed {
            inner.insert("keyed".to_owned(), JsonValue::Bool(keyed));
        }
        let mut map = Map::new();
        map.insert("range".to_owned(), JsonValue::Object(inner));
        Agg {
            spec: Ok(map),
            sub_aggs: builder.sub_aggs,
        }
    }
}

/// Builder for a numeric `histogram` bucket aggregation.
#[derive(Debug, Clone, PartialEq)]
pub struct HistogramAgg {
    field: String,
    interval: f64,
    min_doc_count: Option<u64>,
    offset: Option<f64>,
    extended_bounds: Option<(f64, f64)>,
    hard_bounds: Option<(f64, f64)>,
    keyed: Option<bool>,
    sub_aggs: Vec<(String, Agg)>,
}

impl HistogramAgg {
    /// Sets the minimum document count required for a bucket to be returned.
    #[must_use]
    pub const fn min_doc_count(mut self, count: u64) -> Self {
        self.min_doc_count = Some(count);
        self
    }

    /// Shifts bucket boundaries by `offset`.
    #[must_use]
    pub const fn offset(mut self, offset: f64) -> Self {
        self.offset = Some(offset);
        self
    }

    /// Sets `extended_bounds: { min, max }`.
    #[must_use]
    pub const fn extended_bounds(mut self, min: f64, max: f64) -> Self {
        self.extended_bounds = Some((min, max));
        self
    }

    /// Sets `hard_bounds: { min, max }`.
    #[must_use]
    pub const fn hard_bounds(mut self, min: f64, max: f64) -> Self {
        self.hard_bounds = Some((min, max));
        self
    }

    /// Sets whether buckets are returned keyed by stringified boundary.
    #[must_use]
    pub const fn keyed(mut self, keyed: bool) -> Self {
        self.keyed = Some(keyed);
        self
    }

    /// Attaches a nested sub-aggregation.
    #[must_use]
    pub fn agg(mut self, name: impl Into<String>, sub: impl Into<Agg>) -> Self {
        self.sub_aggs.push((name.into(), sub.into()));
        self
    }
}

impl From<HistogramAgg> for Agg {
    fn from(builder: HistogramAgg) -> Self {
        if let Err(err) = validate_agg_field(&builder.field) {
            return Agg {
                spec: Err(err),
                sub_aggs: builder.sub_aggs,
            };
        }
        if !builder.interval.is_finite() || builder.interval <= 0.0 {
            return Agg {
                spec: Err(ValidationError::InvalidAggSpec(format!(
                    "histogram interval {} must be finite and > 0.0",
                    builder.interval
                ))),
                sub_aggs: builder.sub_aggs,
            };
        }
        let mut inner = Map::new();
        inner.insert("field".to_owned(), JsonValue::String(builder.field));
        inner.insert("interval".to_owned(), json!(builder.interval));
        if let Some(min_doc_count) = builder.min_doc_count {
            inner.insert("min_doc_count".to_owned(), json!(min_doc_count));
        }
        if let Some(offset) = builder.offset {
            if !offset.is_finite() {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(
                        "histogram offset must be finite".into(),
                    )),
                    sub_aggs: builder.sub_aggs,
                };
            }
            inner.insert("offset".to_owned(), json!(offset));
        }
        if let Some((min, max)) = builder.extended_bounds {
            if !min.is_finite() || !max.is_finite() || max < min {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(
                        "histogram extended_bounds must be finite with max >= min".into(),
                    )),
                    sub_aggs: builder.sub_aggs,
                };
            }
            inner.insert(
                "extended_bounds".to_owned(),
                json!({ "min": min, "max": max }),
            );
        }
        if let Some((min, max)) = builder.hard_bounds {
            if !min.is_finite() || !max.is_finite() || max < min {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(
                        "histogram hard_bounds must be finite with max >= min".into(),
                    )),
                    sub_aggs: builder.sub_aggs,
                };
            }
            inner.insert("hard_bounds".to_owned(), json!({ "min": min, "max": max }));
        }
        if let Some(keyed) = builder.keyed {
            inner.insert("keyed".to_owned(), JsonValue::Bool(keyed));
        }
        let mut map = Map::new();
        map.insert("histogram".to_owned(), JsonValue::Object(inner));
        Agg {
            spec: Ok(map),
            sub_aggs: builder.sub_aggs,
        }
    }
}

/// Builder for a `date_histogram` bucket aggregation.
#[derive(Debug, Clone, PartialEq)]
pub struct DateHistogramAgg {
    field: String,
    fixed_interval: Option<String>,
    calendar_interval: Option<String>,
    min_doc_count: Option<u64>,
    offset: Option<String>,
    time_zone: Option<String>,
    keyed: Option<bool>,
    sub_aggs: Vec<(String, Agg)>,
}

impl DateHistogramAgg {
    /// Sets the minimum document count required for a bucket to be returned.
    #[must_use]
    pub const fn min_doc_count(mut self, count: u64) -> Self {
        self.min_doc_count = Some(count);
        self
    }

    /// Sets an interval offset such as `"+6h"` or `"-1d"`.
    #[must_use]
    pub fn offset(mut self, offset: impl Into<String>) -> Self {
        self.offset = Some(offset.into());
        self
    }

    /// Sets the IANA time zone or UTC offset (e.g. `"UTC"`, `"+03:30"`).
    #[must_use]
    pub fn time_zone(mut self, tz: impl Into<String>) -> Self {
        self.time_zone = Some(tz.into());
        self
    }

    /// Sets whether buckets are returned keyed by timestamp string.
    #[must_use]
    pub const fn keyed(mut self, keyed: bool) -> Self {
        self.keyed = Some(keyed);
        self
    }

    /// Attaches a nested sub-aggregation.
    #[must_use]
    pub fn agg(mut self, name: impl Into<String>, sub: impl Into<Agg>) -> Self {
        self.sub_aggs.push((name.into(), sub.into()));
        self
    }
}

impl From<DateHistogramAgg> for Agg {
    fn from(builder: DateHistogramAgg) -> Self {
        if let Err(err) = validate_agg_field(&builder.field) {
            return Agg {
                spec: Err(err),
                sub_aggs: builder.sub_aggs,
            };
        }
        let mut inner = Map::new();
        inner.insert("field".to_owned(), JsonValue::String(builder.field));
        match (builder.fixed_interval, builder.calendar_interval) {
            (Some(fixed), None) => {
                if fixed.trim().is_empty() {
                    return Agg {
                        spec: Err(ValidationError::InvalidAggSpec(
                            "date_histogram fixed_interval must not be empty".into(),
                        )),
                        sub_aggs: builder.sub_aggs,
                    };
                }
                inner.insert("fixed_interval".to_owned(), JsonValue::String(fixed));
            }
            (None, Some(cal)) => {
                if cal.trim().is_empty() {
                    return Agg {
                        spec: Err(ValidationError::InvalidAggSpec(
                            "date_histogram calendar_interval must not be empty".into(),
                        )),
                        sub_aggs: builder.sub_aggs,
                    };
                }
                inner.insert("calendar_interval".to_owned(), JsonValue::String(cal));
            }
            _ => {
                return Agg {
                    spec: Err(ValidationError::InvalidAggSpec(
                        "date_histogram requires either fixed_interval or calendar_interval".into(),
                    )),
                    sub_aggs: builder.sub_aggs,
                };
            }
        }
        if let Some(min_doc_count) = builder.min_doc_count {
            inner.insert("min_doc_count".to_owned(), json!(min_doc_count));
        }
        if let Some(offset) = builder.offset {
            inner.insert("offset".to_owned(), JsonValue::String(offset));
        }
        if let Some(tz) = builder.time_zone {
            inner.insert("time_zone".to_owned(), JsonValue::String(tz));
        }
        if let Some(keyed) = builder.keyed {
            inner.insert("keyed".to_owned(), JsonValue::Bool(keyed));
        }
        let mut map = Map::new();
        map.insert("date_histogram".to_owned(), JsonValue::Object(inner));
        Agg {
            spec: Ok(map),
            sub_aggs: builder.sub_aggs,
        }
    }
}

/// Builder for a `percentiles` metric aggregation.
#[derive(Debug, Clone, PartialEq)]
pub struct PercentilesAgg {
    field: String,
    percents: Vec<f64>,
    keyed: Option<bool>,
}

impl PercentilesAgg {
    /// Sets the requested percentile points (each in `0.0..=100.0`).
    #[must_use]
    pub fn percents(mut self, percents: impl IntoIterator<Item = f64>) -> Self {
        self.percents = percents.into_iter().collect();
        self
    }

    /// Sets whether percentiles are returned as a keyed map (`"keyed": true`).
    #[must_use]
    pub const fn keyed(mut self, keyed: bool) -> Self {
        self.keyed = Some(keyed);
        self
    }
}

impl From<PercentilesAgg> for Agg {
    fn from(builder: PercentilesAgg) -> Self {
        if let Err(err) = validate_agg_field(&builder.field) {
            return Agg {
                spec: Err(err),
                sub_aggs: Vec::new(),
            };
        }
        let mut inner = Map::new();
        inner.insert("field".to_owned(), JsonValue::String(builder.field));
        if !builder.percents.is_empty() {
            for &p in &builder.percents {
                if !p.is_finite() || !(0.0..=100.0).contains(&p) {
                    return Agg::invalid(format!(
                        "percentile value {p} must be finite and within 0.0..=100.0"
                    ));
                }
            }
            inner.insert("percents".to_owned(), json!(builder.percents));
        }
        if let Some(keyed) = builder.keyed {
            inner.insert("keyed".to_owned(), JsonValue::Bool(keyed));
        }
        let mut map = Map::new();
        map.insert("percentiles".to_owned(), JsonValue::Object(inner));
        Agg::from_map(map)
    }
}

/// Builder for a `cardinality` metric aggregation.
#[derive(Debug, Clone, PartialEq)]
pub struct CardinalityAgg {
    field: String,
    precision_threshold: Option<u32>,
    missing: Option<JsonValue>,
}

impl CardinalityAgg {
    /// Sets the HyperLogLog precision threshold.
    #[must_use]
    pub const fn precision_threshold(mut self, threshold: u32) -> Self {
        self.precision_threshold = Some(threshold);
        self
    }

    /// Sets the fallback value for documents missing this field.
    #[must_use]
    pub fn missing(mut self, value: impl Into<JsonValue>) -> Self {
        self.missing = Some(value.into());
        self
    }
}

impl From<CardinalityAgg> for Agg {
    fn from(builder: CardinalityAgg) -> Self {
        if let Err(err) = validate_agg_field(&builder.field) {
            return Agg {
                spec: Err(err),
                sub_aggs: Vec::new(),
            };
        }
        let mut inner = Map::new();
        inner.insert("field".to_owned(), JsonValue::String(builder.field));
        if let Some(threshold) = builder.precision_threshold {
            inner.insert("precision_threshold".to_owned(), json!(threshold));
        }
        if let Some(missing) = builder.missing {
            inner.insert("missing".to_owned(), missing);
        }
        let mut map = Map::new();
        map.insert("cardinality".to_owned(), JsonValue::Object(inner));
        Agg::from_map(map)
    }
}

/// Builder for a `top_hits` metric aggregation.
#[derive(Debug, Clone, PartialEq)]
pub struct TopHitsAgg {
    size: Option<u32>,
    from: Option<u32>,
    sort: Vec<(String, AggOrder)>,
    docvalue_fields: Vec<String>,
}

impl TopHitsAgg {
    /// Sets the maximum number of hits returned per bucket.
    #[must_use]
    pub const fn size(mut self, size: u32) -> Self {
        self.size = Some(size);
        self
    }

    /// Sets the hit offset within each bucket.
    #[must_use]
    pub const fn from(mut self, from: u32) -> Self {
        self.from = Some(from);
        self
    }

    /// Adds a sort key to `top_hits`.
    #[must_use]
    pub fn sort(mut self, field: impl Into<String>, dir: AggOrder) -> Self {
        self.sort.push((field.into(), dir));
        self
    }

    /// Adds an ascending sort key to `top_hits`.
    #[must_use]
    pub fn sort_asc(self, field: impl Into<String>) -> Self {
        self.sort(field, AggOrder::Asc)
    }

    /// Adds a descending sort key to `top_hits`.
    #[must_use]
    pub fn sort_desc(self, field: impl Into<String>) -> Self {
        self.sort(field, AggOrder::Desc)
    }

    /// Sets the `docvalue_fields` returned for each hit.
    #[must_use]
    pub fn docvalue_fields<I, S>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.docvalue_fields = fields.into_iter().map(Into::into).collect();
        self
    }
}

impl From<TopHitsAgg> for Agg {
    fn from(builder: TopHitsAgg) -> Self {
        if builder.size == Some(0) {
            return Agg::invalid("top_hits size must be >= 1");
        }
        let mut inner = Map::new();
        if let Some(size) = builder.size {
            inner.insert("size".to_owned(), json!(size));
        }
        if let Some(from) = builder.from {
            inner.insert("from".to_owned(), json!(from));
        }
        if !builder.sort.is_empty() {
            let mut sort_list = Vec::with_capacity(builder.sort.len());
            for (field, dir) in builder.sort {
                if let Err(err) = validate_agg_field(&field) {
                    return Agg {
                        spec: Err(err),
                        sub_aggs: Vec::new(),
                    };
                }
                let mut entry = Map::new();
                entry.insert(field, JsonValue::String(dir.as_str().to_owned()));
                sort_list.push(JsonValue::Object(entry));
            }
            inner.insert("sort".to_owned(), JsonValue::Array(sort_list));
        }
        if !builder.docvalue_fields.is_empty() {
            for field in &builder.docvalue_fields {
                if let Err(err) = validate_agg_field(field) {
                    return Agg {
                        spec: Err(err),
                        sub_aggs: Vec::new(),
                    };
                }
            }
            inner.insert("docvalue_fields".to_owned(), json!(builder.docvalue_fields));
        }
        let mut map = Map::new();
        map.insert("top_hits".to_owned(), JsonValue::Object(inner));
        Agg::from_map(map)
    }
}

/// Builder for a `pdb.agg(...)` expression, supporting standalone bound calls,
/// per-aggregate `FILTER (WHERE ...)`, and window facet calls (`OVER ()`).
#[derive(Debug, Clone)]
pub struct AggExpr {
    spec: Agg,
    visibility: AggregateVisibility,
    filter: Option<Expr>,
}

impl AggExpr {
    /// Returns the configured [`AggregateVisibility`].
    #[must_use]
    pub const fn visibility(&self) -> AggregateVisibility {
        self.visibility
    }

    /// Returns a reference to the underlying [`Agg`] specification.
    #[must_use]
    pub const fn spec(&self) -> &Agg {
        &self.spec
    }

    /// Attaches a SQL `FILTER (WHERE cond)` clause to this aggregation.
    #[must_use]
    pub fn filter(mut self, cond: Expr) -> Self {
        self.filter = Some(cond);
        self
    }

    /// Renders a standalone `pdb.agg($1::jsonb[, '<visibility>']) [FILTER (WHERE ...)]` expression,
    /// binding the JSON specification as a query parameter cast to `jsonb`.
    pub fn try_into_expr(self) -> Result<Expr, ValidationError> {
        let json_str = self.spec.to_json_string()?;
        let call = match self.visibility {
            AggregateVisibility::Transaction => format!("{FN_AGG}($1::jsonb)"),
            vis => format!("{FN_AGG}($1::jsonb, '{}')", vis.as_str()),
        };
        match self.filter {
            Some(cond) => Ok(Expr::cust_with_exprs(
                format!("{call} FILTER (WHERE $2)"),
                [Expr::val(json_str), cond],
            )),
            None => Ok(Expr::cust_with_exprs(call, [Expr::val(json_str)])),
        }
    }

    /// Renders a standalone `pdb.agg($1::jsonb[, '<visibility>'])` expression.
    ///
    /// # Panics
    ///
    /// Panics if the underlying [`Agg`] specification fails validation. Use
    /// [`Self::try_into_expr`] when constructing specs from untrusted input.
    #[must_use]
    pub fn into_expr(self) -> Expr {
        self.try_into_expr()
            .expect("invalid ParadeDB Agg specification; use try_into_expr for fallible input")
    }

    /// Renders a window facet `pdb.agg('<escaped json>'[, '<visibility>']) [FILTER (WHERE ...)] OVER ()`.
    ///
    /// Per ParadeDB's window-facet planner rules, the JSON specification is inlined as a
    /// properly single-quote-escaped SQL string literal in `OVER ()` clauses.
    pub fn try_over(self) -> Result<Expr, ValidationError> {
        let json_str = self.spec.to_json_string()?;
        let lit = quote_sql_string(&json_str);
        let call = match self.visibility {
            AggregateVisibility::Transaction => format!("{FN_AGG}({lit})"),
            vis => format!("{FN_AGG}({lit}, '{}')", vis.as_str()),
        };
        match self.filter {
            Some(cond) => Ok(Expr::cust_with_exprs(
                format!("{call} FILTER (WHERE $1) OVER ()"),
                [cond],
            )),
            None => Ok(Expr::cust(format!("{call} OVER ()"))),
        }
    }

    /// Renders a window facet `pdb.agg('<escaped json>'[, '<visibility>']) [FILTER (WHERE ...)] OVER ()`.
    ///
    /// # Panics
    ///
    /// Panics if the underlying [`Agg`] specification fails validation. Use
    /// [`Self::try_over`] when constructing specs from untrusted input.
    #[must_use]
    pub fn over(self) -> Expr {
        self.try_over()
            .expect("invalid ParadeDB Agg specification; use try_over for fallible input")
    }
}

impl From<AggExpr> for Expr {
    fn from(agg_expr: AggExpr) -> Self {
        agg_expr.into_expr()
    }
}

/// Builder for a grouped cross-group facet: `pdb.combine_agg(pdb.agg(...)) OVER ()`.
#[derive(Debug, Clone)]
pub struct CombineAggExpr {
    inner: AggExpr,
    outer_filter: Option<Expr>,
}

impl CombineAggExpr {
    /// Attaches a SQL `FILTER (WHERE cond)` clause to the outer `pdb.combine_agg(...)` call.
    #[must_use]
    pub fn filter(mut self, cond: Expr) -> Self {
        self.outer_filter = Some(cond);
        self
    }

    /// Renders `pdb.combine_agg(pdb.agg('<escaped json>'[, '<visibility>']) [FILTER (WHERE ...)]) [FILTER (WHERE ...)] OVER ()`.
    pub fn try_over(self) -> Result<Expr, ValidationError> {
        if self.inner.spec.uses_filter_agg() {
            return Err(ValidationError::CombineAggRejectsFilter);
        }
        let json_str = self.inner.spec.to_json_string()?;
        let lit = quote_sql_string(&json_str);
        let inner_call = match self.inner.visibility {
            AggregateVisibility::Transaction => format!("{FN_AGG}({lit})"),
            vis => format!("{FN_AGG}({lit}, '{}')", vis.as_str()),
        };

        let mut exprs = Vec::new();
        let inner_sql = if let Some(inner_cond) = self.inner.filter {
            exprs.push(inner_cond);
            format!("{inner_call} FILTER (WHERE ${})", exprs.len())
        } else {
            inner_call
        };

        let outer_sql = if let Some(outer_cond) = self.outer_filter {
            exprs.push(outer_cond);
            format!(
                "{FN_COMBINE_AGG}({inner_sql}) FILTER (WHERE ${}) OVER ()",
                exprs.len()
            )
        } else {
            format!("{FN_COMBINE_AGG}({inner_sql}) OVER ()")
        };

        if exprs.is_empty() {
            Ok(Expr::cust(outer_sql))
        } else {
            Ok(Expr::cust_with_exprs(outer_sql, exprs))
        }
    }

    /// Renders `pdb.combine_agg(pdb.agg(...)) OVER ()`.
    ///
    /// # Panics
    ///
    /// Panics if the specification fails validation. Use [`Self::try_over`] for fallible input.
    #[must_use]
    pub fn over(self) -> Expr {
        self.try_over()
            .expect("invalid ParadeDB combine_agg specification; use try_over for fallible input")
    }
}

/// Starts a `pdb.agg(spec, visibility)` expression builder.
///
/// Call `.over()` for a window facet (inlines escaped JSON literal) or convert directly
/// into an [`Expr`] (binds JSON as `$1::jsonb`) for a standalone aggregate query.
#[must_use]
pub fn agg(spec: impl Into<Agg>, visibility: AggregateVisibility) -> AggExpr {
    AggExpr {
        spec: spec.into(),
        visibility,
        filter: None,
    }
}

/// Fallible version of [`agg`] that validates `spec` immediately.
pub fn try_agg(
    spec: impl Into<Agg>,
    visibility: AggregateVisibility,
) -> Result<AggExpr, ValidationError> {
    let spec = spec.into();
    spec.validate()?;
    Ok(AggExpr {
        spec,
        visibility,
        filter: None,
    })
}

/// Starts a `pdb.agg(spec)` expression builder using the default
/// [`AggregateVisibility::Transaction`] visibility.
#[must_use]
pub fn agg_default(spec: impl Into<Agg>) -> AggExpr {
    agg(spec, AggregateVisibility::Transaction)
}

/// Wraps an [`AggExpr`] in `pdb.combine_agg(...)` for cross-group facets in `GROUP BY` queries.
///
/// Rejects `filter` JSON aggregates (such as [`Agg::filter_all`]) with
/// [`ValidationError::CombineAggRejectsFilter`]; use [`Agg::value_count`] on a non-null
/// scalar field instead.
pub fn combine_agg(inner: AggExpr) -> Result<CombineAggExpr, ValidationError> {
    inner.spec.validate()?;
    if inner.spec.uses_filter_agg() {
        return Err(ValidationError::CombineAggRejectsFilter);
    }
    Ok(CombineAggExpr {
        inner,
        outer_filter: None,
    })
}

/// Returns `true` if `sql` contains any `pdb.agg(...)` invocation.
#[must_use]
pub fn sql_has_pdb_agg(sql: &str) -> bool {
    !sql_extract_agg_visibilities(sql).is_empty()
}

/// Validates that `select` has a ParadeDB search predicate (or `.pdb_all(key)`) for
/// `pdb.agg(...)` / window facets and that every `pdb.agg` call shares one visibility mode.
pub fn validate_select_for_agg(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, _) = select.build(PostgresQueryBuilder);
    if !crate::scoring::select_has_paradedb_predicate(select) {
        return Err(ValidationError::MissingParadeDbPredicate {
            context: "pdb.agg / window facets",
        });
    }
    validate_sql_agg_visibility(&sql)
}

/// Validates that every `pdb.agg(...)` call in `select` uses the same visibility mode.
///
/// Omitting the second argument to `pdb.agg` is equivalent to `'transaction'`.
pub fn validate_select_agg_visibility(select: &SelectStatement) -> Result<(), ValidationError> {
    let (sql, _) = select.build(PostgresQueryBuilder);
    validate_sql_agg_visibility(&sql)
}

/// Validates that every `pdb.agg(...)` call in rendered SQL uses the same visibility mode.
pub(crate) fn validate_sql_agg_visibility(sql: &str) -> Result<(), ValidationError> {
    let visibilities = sql_extract_agg_visibilities(sql);
    let mut distinct: Vec<String> = Vec::new();
    for vis in visibilities {
        if !distinct.iter().any(|existing| existing == &vis) {
            distinct.push(vis);
        }
    }
    if distinct.len() > 1 {
        return Err(ValidationError::MixedAggregateVisibility { found: distinct });
    }
    Ok(())
}

/// Extracts the normalized visibility string (`"transaction"`, `"raw"`, or `"threshold"`)
/// for every `pdb.agg(...)` invocation in `sql`.
#[must_use]
pub fn sql_extract_agg_visibilities(sql: &str) -> Vec<String> {
    let bytes = sql.as_bytes();
    let needle = b"pdb.agg(";
    let mut results = Vec::new();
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
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            in_double = true;
            i += 1;
            continue;
        }

        if bytes[i..].starts_with(needle) {
            let before_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            if before_ok {
                let args_start = i + needle.len();
                if let Some((args, next_idx)) = extract_call_args(sql, args_start) {
                    results.push(parse_agg_visibility_arg(args));
                    i = next_idx;
                    continue;
                }
            }
        }
        i += 1;
    }

    results
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn extract_call_args(sql: &str, start: usize) -> Option<(&str, usize)> {
    let bytes = sql.as_bytes();
    let mut i = start;
    let mut depth = 1usize;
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

        match bytes[i] {
            b'\'' => in_single = true,
            b'"' => in_double = true,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&sql[start..i], i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_agg_visibility_arg(args: &str) -> String {
    let bytes = args.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    let mut second_arg_start = None;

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
                second_arg_start = Some(i + 1);
                break;
            }
            _ => {}
        }
        i += 1;
    }

    let Some(start) = second_arg_start else {
        return AggregateVisibility::Transaction.as_str().to_owned();
    };
    let raw = args[start..].trim();
    let val = raw.split_once("=>").map_or(raw, |(_, rhs)| rhs.trim());
    let lowered = val.trim_matches('\'').to_ascii_lowercase();
    match lowered.as_str() {
        "raw" | "false" => AggregateVisibility::Raw.as_str().to_owned(),
        "threshold" => AggregateVisibility::Threshold.as_str().to_owned(),
        "transaction" | "true" | "" => AggregateVisibility::Transaction.as_str().to_owned(),
        other => other.to_owned(),
    }
}

fn validate_agg_field(field: &str) -> Result<(), ValidationError> {
    if field.trim().is_empty() {
        return Err(ValidationError::InvalidAggSpec(
            "aggregation field name must not be empty".into(),
        ));
    }
    Ok(())
}

/// SQL `FILTER (WHERE <predicate>)` bucket aggregation entry for [`FiltersAgg`].
///
/// ParadeDB computes multi-filter bucket aggregations via:
/// `pdb.agg('{"filter": "*"}') FILTER (WHERE <predicate>) AS "<name>"`.
#[derive(Debug, Clone)]
pub struct FiltersAgg {
    buckets: Vec<(String, Expr)>,
    visibility: AggregateVisibility,
}

impl FiltersAgg {
    /// Creates a new filters bucket aggregation from `(alias_name, predicate)` pairs.
    pub fn new<I, S>(buckets: I) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = (S, Expr)>,
        S: Into<String>,
    {
        let items: Vec<(String, Expr)> = buckets.into_iter().map(|(n, e)| (n.into(), e)).collect();
        if items.is_empty() {
            return Err(ValidationError::EmptyFiltersAgg);
        }
        for (name, _) in &items {
            validate_agg_field(name)?;
        }
        Ok(Self {
            buckets: items,
            visibility: AggregateVisibility::Transaction,
        })
    }

    /// Sets the [`AggregateVisibility`] used by every bucket in this filters aggregation.
    #[must_use]
    pub const fn visibility(mut self, visibility: AggregateVisibility) -> Self {
        self.visibility = visibility;
        self
    }

    /// Builds `(alias, Expr)` projection pairs emitting
    /// `pdb.agg('{"filter": "*"}') FILTER (WHERE <predicate>)`.
    pub fn to_select_exprs(&self) -> Result<Vec<(String, Expr)>, ValidationError> {
        let mut out = Vec::with_capacity(self.buckets.len());
        for (name, pred) in &self.buckets {
            let agg_call = match self.visibility {
                AggregateVisibility::Transaction => "pdb.agg('{\"filter\": \"*\"}')",
                AggregateVisibility::Raw => "pdb.agg('{\"filter\": \"*\"}', false)",
                AggregateVisibility::Threshold => "pdb.agg('{\"filter\": \"*\"}', 'threshold')",
            };
            let expr =
                Expr::cust_with_exprs(format!("{agg_call} FILTER (WHERE $1)"), [pred.clone()]);
            out.push((name.clone(), expr));
        }
        Ok(out)
    }
}

impl Agg {
    /// Creates a ParadeDB `filters` bucket aggregation using `pdb.agg(...) FILTER (WHERE ...)`.
    pub fn filters<I, S>(buckets: I) -> Result<FiltersAgg, ValidationError>
    where
        I: IntoIterator<Item = (S, Expr)>,
        S: Into<String>,
    {
        FiltersAgg::new(buckets)
    }
}

// --- Typed facet decode structs ---

/// Single bucket in a [`TermsFacet`] response.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TermsBucket {
    /// Bucket term key (string, number, or boolean).
    pub key: serde_json::Value,
    /// Number of matching documents in this bucket.
    pub doc_count: u64,
}

/// Decoded response for a `terms` facet aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TermsFacet {
    /// Ordered term buckets.
    pub buckets: Vec<TermsBucket>,
    /// Upper bound on document count error across shards/segments.
    #[serde(default)]
    pub doc_count_error_upper_bound: Option<u64>,
    /// Sum of document counts omitted from the returned top buckets.
    #[serde(default)]
    pub sum_other_doc_count: Option<u64>,
}

/// Single bucket in a [`RangeFacet`] response.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RangeFacetBucket {
    /// Optional bucket label.
    #[serde(default)]
    pub key: Option<String>,
    /// Inclusive lower bound (`from`).
    #[serde(default)]
    pub from: Option<f64>,
    /// Exclusive upper bound (`to`).
    #[serde(default)]
    pub to: Option<f64>,
    /// Number of matching documents in this range.
    pub doc_count: u64,
}

/// Decoded response for a `range` facet aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RangeFacet {
    /// Range buckets.
    pub buckets: Vec<RangeFacetBucket>,
}

/// Single bucket in a [`HistogramFacet`] response.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HistogramBucket {
    /// Numeric bucket key.
    pub key: f64,
    /// Document count in this histogram bucket.
    pub doc_count: u64,
}

/// Decoded response for a `histogram` facet aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HistogramFacet {
    /// Histogram buckets.
    pub buckets: Vec<HistogramBucket>,
}

/// Single bucket in a [`DateHistogramFacet`] response.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DateHistogramBucket {
    /// Epoch milliseconds or numeric key.
    pub key: serde_json::Value,
    /// Formatted ISO-8601 date string when returned by ParadeDB.
    #[serde(default)]
    pub key_as_string: Option<String>,
    /// Document count in this date bucket.
    pub doc_count: u64,
}

/// Decoded response for a `date_histogram` facet aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DateHistogramFacet {
    /// Date histogram buckets.
    pub buckets: Vec<DateHistogramBucket>,
}

/// Decoded single-value metric (`avg`, `sum`, `min`, `max`, `value_count`, `filter`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MetricValue {
    /// Metric value (`None` when the aggregation matched zero documents).
    pub value: Option<f64>,
}

/// Decoded response for a `stats` / `extended_stats` metric aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StatsFacet {
    /// Document count.
    pub count: u64,
    /// Minimum value.
    #[serde(default)]
    pub min: Option<f64>,
    /// Maximum value.
    #[serde(default)]
    pub max: Option<f64>,
    /// Arithmetic mean.
    #[serde(default)]
    pub avg: Option<f64>,
    /// Sum of values.
    #[serde(default)]
    pub sum: Option<f64>,
}

/// Decoded response for a `percentiles` metric aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PercentilesFacet {
    /// Map of percentile key (e.g. `"50.0"`, `"95.0"`) to value.
    pub values: std::collections::BTreeMap<String, Option<f64>>,
}

/// Decoded response for a `cardinality` metric aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CardinalityFacet {
    /// Approximate distinct value count.
    pub value: u64,
}

/// Single hit inside [`TopHitsFacet`].
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TopHit {
    /// Sort key values for this hit.
    #[serde(default)]
    pub sort: Vec<serde_json::Value>,
    /// Stored/columnar document fields returned by `top_hits`.
    #[serde(default)]
    pub docvalue_fields: serde_json::Map<String, serde_json::Value>,
}

/// Decoded response for a `top_hits` aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TopHitsFacet {
    /// Matching top hits.
    pub hits: Vec<TopHit>,
}

/// Named bucket in a [`FiltersFacet`] response.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FilterBucket {
    /// Filter bucket alias.
    pub name: String,
    /// Number of matching documents (from `{"value": N}`).
    pub doc_count: u64,
}

/// Decoded response for a `filters` bucket aggregation.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FiltersFacet {
    /// Named filter buckets.
    pub buckets: Vec<FilterBucket>,
}

/// Typed enum wrapping any decoded ParadeDB facet response.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum FacetResult {
    /// `terms` bucket aggregation.
    Terms(TermsFacet),
    /// `range` bucket aggregation.
    Range(RangeFacet),
    /// `histogram` bucket aggregation.
    Histogram(HistogramFacet),
    /// `date_histogram` bucket aggregation.
    DateHistogram(DateHistogramFacet),
    /// `stats` metric aggregation.
    Stats(StatsFacet),
    /// `percentiles` metric aggregation.
    Percentiles(PercentilesFacet),
    /// `cardinality` metric aggregation.
    Cardinality(CardinalityFacet),
    /// `top_hits` aggregation.
    TopHits(TopHitsFacet),
    /// `filters` bucket aggregation.
    Filters(FiltersFacet),
    /// Single-value metric (`avg`, `sum`, `min`, `max`, `value_count`, `filter`).
    Metric(MetricValue),
    /// Fallback raw JSON value.
    Raw(serde_json::Value),
}

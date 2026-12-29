//! Typed facet decoding helpers for ParadeDB `pdb.agg` responses.
//!
//! ```
//! use sea_orm_paradedb::facet::{TermsFacet, decode_facet};
//! use serde_json::json;
//!
//! let raw = json!({"buckets": [{"key": "footwear", "doc_count": 3}]});
//! let terms: TermsFacet = decode_facet(&raw).unwrap();
//! assert_eq!(terms.buckets.len(), 1);
//! assert_eq!(terms.buckets[0].doc_count, 3);
//! ```

use sea_orm::{DbErr, QueryResult};
use serde::de::DeserializeOwned;

use crate::error::ParadeDbError;

pub use sea_query_paradedb::agg::{
    CardinalityFacet, DateHistogramBucket, DateHistogramFacet, FacetResult, FilterBucket,
    FiltersAgg, FiltersFacet, HistogramBucket, HistogramFacet, MetricValue, PercentilesFacet,
    RangeFacet, RangeFacetBucket, StatsFacet, TermsBucket, TermsFacet, TopHit, TopHitsFacet,
};

/// Decodes a raw `serde_json::Value` returned by `pdb.agg(...)` into a typed facet struct
/// (such as [`TermsFacet`], [`RangeFacet`], [`HistogramFacet`], [`StatsFacet`], or [`MetricValue`]).
pub fn decode_facet<T: DeserializeOwned>(value: &serde_json::Value) -> Result<T, ParadeDbError> {
    serde_json::from_value(value.clone()).map_err(|err| {
        ParadeDbError::Database(DbErr::Type(format!(
            "failed to decode ParadeDB facet: {err}"
        )))
    })
}

/// Decodes a raw `serde_json::Value` into the untagged [`FacetResult`] enum.
pub fn decode_facet_result(value: &serde_json::Value) -> Result<FacetResult, ParadeDbError> {
    decode_facet(value)
}

/// Decodes a `FiltersAgg` row (`SELECT pdb.agg(...) FILTER (WHERE ...) AS <name>, ...`)
/// into a typed [`FiltersFacet`].
pub fn decode_filters_facet(
    row: &QueryResult,
    bucket_names: &[&str],
) -> Result<FiltersFacet, ParadeDbError> {
    let mut buckets = Vec::with_capacity(bucket_names.len());
    for &name in bucket_names {
        let raw: serde_json::Value = row.try_get("", name)?;
        let metric: MetricValue = decode_facet(&raw)?;
        let count = metric.value.map_or(0, |v| {
            if v.is_finite() && v >= 0.0 {
                v as u64
            } else {
                0
            }
        });
        buckets.push(FilterBucket {
            name: name.to_string(),
            doc_count: count,
        });
    }
    Ok(FiltersFacet { buckets })
}

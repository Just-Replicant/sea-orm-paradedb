//! `pg_search` version floor checks and capability gates for ParadeDB 0.28.4+.
//!
//! ```
//! use sea_query_paradedb::version::{
//!     MIN_PG_SEARCH_VERSION, TARGET_PG_SEARCH_VERSION, ensure_pg_search_version,
//!     pg_search_capabilities, pg_search_version_meets_floor,
//! };
//!
//! assert!(pg_search_version_meets_floor("0.28.4-pg17"));
//! assert!(ensure_pg_search_version(MIN_PG_SEARCH_VERSION).is_ok());
//! assert!(ensure_pg_search_version("0.28.3").is_err());
//! let caps = pg_search_capabilities(TARGET_PG_SEARCH_VERSION);
//! assert!(caps.json_dynamic);
//! ```

use crate::error::ValidationError;

/// Minimum supported `pg_search` version.
pub const MIN_PG_SEARCH_VERSION: &str = "0.28.4";

/// ParadeDB / `pg_search` version this crate targets.
pub const TARGET_PG_SEARCH_VERSION: &str = "0.28.4";

/// Feature gates derived from a `pg_search` version string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PgSearchCapabilities {
    /// Raw version string that was probed.
    pub version: String,
    /// Minimum supported version floor.
    pub floor: &'static str,
    /// Target `pg_search` version for this crate release.
    pub target: &'static str,
    /// Whether the version meets [`MIN_PG_SEARCH_VERSION`].
    pub meets_floor: bool,
    /// Whether `pdb.json_dynamic` is supported (`0.28.4+`).
    pub json_dynamic: bool,
    /// Whether `expand_dots=false` JSON key handling is supported (`0.28.5+`).
    pub expand_dots: bool,
    /// Whether scalar-subquery query vectors are supported in joins and chunked search (`0.28.5+`).
    pub scalar_subquery_in_joins: bool,
}

/// Returns `true` when `version` is at least [`MIN_PG_SEARCH_VERSION`].
///
/// Accepts values such as `0.28.4`, `0.28.5`, and `0.28.4-pg17`.
#[must_use]
pub fn pg_search_version_meets_floor(version: &str) -> bool {
    version_at_least(version, MIN_PG_SEARCH_VERSION)
}

/// Returns `true` when `version` is at least `required`.
#[must_use]
pub fn version_at_least(version: &str, required: &str) -> bool {
    parse_pg_search_version(version)
        .zip(parse_pg_search_version(required))
        .is_some_and(|(found, min)| found >= min)
}

/// Computes feature gates for a detected `pg_search` version string.
#[must_use]
pub fn pg_search_capabilities(version: &str) -> PgSearchCapabilities {
    PgSearchCapabilities {
        version: version.to_string(),
        floor: MIN_PG_SEARCH_VERSION,
        target: TARGET_PG_SEARCH_VERSION,
        meets_floor: pg_search_version_meets_floor(version),
        json_dynamic: version_at_least(version, "0.28.4"),
        expand_dots: version_at_least(version, "0.28.5"),
        scalar_subquery_in_joins: version_at_least(version, "0.28.5"),
    }
}

/// Rejects a `pg_search` version below [`MIN_PG_SEARCH_VERSION`].
pub fn ensure_pg_search_version(version: &str) -> Result<(), ValidationError> {
    if pg_search_version_meets_floor(version) {
        Ok(())
    } else {
        Err(ValidationError::UnsupportedPgSearchVersion {
            found: version.to_string(),
            floor: MIN_PG_SEARCH_VERSION,
        })
    }
}

/// Parses a `major.minor.patch` prefix from a `pg_search` version string.
#[must_use]
pub fn parse_pg_search_version(version: &str) -> Option<(u64, u64, u64)> {
    let core = version
        .trim()
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()
        .unwrap_or("");
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_accepts_0_28_4_and_later() {
        assert!(!pg_search_version_meets_floor("0.28.0"));
        assert!(!pg_search_version_meets_floor("0.28.3"));
        assert!(pg_search_version_meets_floor("0.28.4"));
        assert!(pg_search_version_meets_floor("0.28.4-pg17"));
        assert!(pg_search_version_meets_floor("0.28.5"));
        assert!(pg_search_version_meets_floor("0.29.0"));
        assert!(ensure_pg_search_version("0.28.3").is_err());
        assert!(ensure_pg_search_version("0.28.4").is_ok());
    }

    #[test]
    fn capabilities_gate_0_28_4_and_0_28_5_features() {
        let c284 = pg_search_capabilities("0.28.4");
        assert!(c284.meets_floor);
        assert!(c284.json_dynamic);
        assert!(!c284.expand_dots);
        assert!(!c284.scalar_subquery_in_joins);

        let c285 = pg_search_capabilities("0.28.5");
        assert!(c285.meets_floor);
        assert!(c285.json_dynamic);
        assert!(c285.expand_dots);
        assert!(c285.scalar_subquery_in_joins);
    }
}

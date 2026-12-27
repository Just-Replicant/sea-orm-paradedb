//! `pg_search` version floor checks for ParadeDB 0.28.x.
//!
//! ```
//! use sea_query_paradedb::version::{
//!     MIN_PG_SEARCH_VERSION, ensure_pg_search_version, pg_search_version_meets_floor,
//! };
//!
//! assert!(pg_search_version_meets_floor("0.28.3-pg17"));
//! assert!(ensure_pg_search_version(MIN_PG_SEARCH_VERSION).is_ok());
//! assert!(ensure_pg_search_version("0.28.0").is_err());
//! ```

use crate::error::ValidationError;

/// Minimum supported `pg_search` version.
pub const MIN_PG_SEARCH_VERSION: &str = "0.28.1";

/// ParadeDB / `pg_search` version this crate targets.
pub const TARGET_PG_SEARCH_VERSION: &str = "0.28.3";

/// Returns `true` when `version` is at least [`MIN_PG_SEARCH_VERSION`].
///
/// Accepts values such as `0.28.1`, `0.28.3`, and `0.28.3-pg17`.
#[must_use]
pub fn pg_search_version_meets_floor(version: &str) -> bool {
    parse_pg_search_version(version)
        .zip(parse_pg_search_version(MIN_PG_SEARCH_VERSION))
        .is_some_and(|(found, floor)| found >= floor)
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

fn parse_pg_search_version(version: &str) -> Option<(u64, u64, u64)> {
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
    fn floor_accepts_0_28_1_and_later() {
        assert!(!pg_search_version_meets_floor("0.28.0"));
        assert!(pg_search_version_meets_floor("0.28.1"));
        assert!(pg_search_version_meets_floor("0.28.3"));
        assert!(pg_search_version_meets_floor("0.28.3-pg17"));
        assert!(pg_search_version_meets_floor("0.29.0"));
        assert!(ensure_pg_search_version("0.28.0").is_err());
        assert!(ensure_pg_search_version("0.28.3").is_ok());
    }
}

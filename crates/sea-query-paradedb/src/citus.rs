//! Citus distributed table helpers for ParadeDB.
//!
//! # Deployment notes
//!
//! - Add both extensions to `shared_preload_libraries` with **`citus` before `pg_search`**:
//!   `shared_preload_libraries = 'citus,pg_search'`.
//! - Distributed tables require a composite primary key that includes the distribution column,
//!   e.g. `PRIMARY KEY (author_id, id)`.
//! - Always call `create_distributed_table` **before** creating the ParadeDB index.
//! - Citus columnar tables do not support ParadeDB custom indexes; use heap tables.
//!
//! ```
//! use sea_query_paradedb::citus;
//!
//! let sql = citus::create_distributed_table("articles", "author_id").unwrap();
//! assert_eq!(sql, "SELECT create_distributed_table('articles', 'author_id')");
//! ```

use crate::error::ValidationError;
use crate::tokenizer::quote_sql_string;

/// Recommended `shared_preload_libraries` setting for Citus + ParadeDB.
pub const CITUS_SHARED_PRELOAD_LIBRARIES: &str = "citus,pg_search";

/// Renders `SELECT create_distributed_table('<table>', '<distribution_column>')`.
pub fn create_distributed_table(
    table: &str,
    distribution_column: &str,
) -> Result<String, ValidationError> {
    if table.trim().is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "table name cannot be empty".to_string(),
        ));
    }
    if distribution_column.trim().is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "distribution column cannot be empty".to_string(),
        ));
    }
    Ok(format!(
        "SELECT create_distributed_table({}, {})",
        quote_sql_string(table),
        quote_sql_string(distribution_column)
    ))
}

/// Renders the two ordered statements required to distribute a table and then
/// create its ParadeDB index:
///
/// 1. `SELECT create_distributed_table('<table>', '<distribution_column>')`
/// 2. `CREATE INDEX ... USING paradedb (...)`
pub fn create_paradedb_index_after_distribute(
    table: &str,
    distribution_column: &str,
    create_index_sql: impl Into<String>,
) -> Result<Vec<String>, ValidationError> {
    let distribute = create_distributed_table(table, distribution_column)?;
    let index_sql = create_index_sql.into();
    if index_sql.trim().is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "CREATE INDEX SQL cannot be empty".to_string(),
        ));
    }
    Ok(vec![distribute, index_sql])
}

/// Asserts that an `EXPLAIN` plan from a Citus-distributed ParadeDB query uses
/// `Citus Adaptive` routing and per-shard `ParadeDB Base Scan` (or `ParadeDB`).
pub fn assert_citus_explain(plan_text: &str) -> Result<(), ValidationError> {
    let has_citus = plan_text.contains("Citus Adaptive");
    let has_paradedb = plan_text.contains("ParadeDB Base Scan") || plan_text.contains("ParadeDB");
    if !has_citus {
        return Err(ValidationError::InvalidIdentifier(
            "EXPLAIN plan is missing 'Citus Adaptive' distributed execution node".to_string(),
        ));
    }
    if !has_paradedb {
        return Err(ValidationError::InvalidIdentifier(
            "EXPLAIN plan is missing per-shard 'ParadeDB Base Scan' node".to_string(),
        ));
    }
    Ok(())
}

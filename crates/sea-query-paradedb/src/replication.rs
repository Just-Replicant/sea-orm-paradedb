//! Logical replication DDL and monitoring helpers for ParadeDB (PostgreSQL 17+ subscriber).
//!
//! Logical replication replicates row changes only — not DDL or ParadeDB indexes.
//! Create the base table on the subscriber first, subscribe and wait for initial copy
//! (`srsubstate = 'r'`), and then build ParadeDB indexes on the subscriber.
//!
//! ```
//! use sea_query_paradedb::replication;
//!
//! let pub_sql = replication::create_publication_sql("paradedb_pub", &["items", "orders"]).unwrap();
//! assert_eq!(pub_sql, r#"CREATE PUBLICATION "paradedb_pub" FOR TABLE "items", "orders""#);
//! ```

use crate::error::ValidationError;
use crate::tokenizer::quote_sql_string;

/// Options for `CREATE SUBSCRIPTION`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionOptions {
    /// Whether to copy existing table data during bootstrap (default: `true`).
    pub copy_data: bool,
    /// Whether to enable the subscription immediately (default: `true`).
    pub enabled: bool,
    /// Optional replication slot name.
    pub slot_name: Option<String>,
}

impl Default for SubscriptionOptions {
    fn default() -> Self {
        Self {
            copy_data: true,
            enabled: true,
            slot_name: None,
        }
    }
}

fn quote_ident(ident: &str) -> Result<String, ValidationError> {
    if ident.trim().is_empty() || ident.contains('\0') {
        return Err(ValidationError::InvalidIdentifier(format!(
            "invalid SQL identifier: {ident:?}"
        )));
    }
    Ok(format!("\"{}\"", ident.replace('"', "\"\"")))
}

/// Renders `CREATE PUBLICATION "<name>" FOR TABLE "<t1>", "<t2>"`.
pub fn create_publication_sql(
    publication_name: &str,
    tables: &[&str],
) -> Result<String, ValidationError> {
    if tables.is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "CREATE PUBLICATION requires at least one table".to_string(),
        ));
    }
    let pub_ident = quote_ident(publication_name)?;
    let mut quoted_tables = Vec::with_capacity(tables.len());
    for t in tables {
        quoted_tables.push(quote_ident(t)?);
    }
    Ok(format!(
        "CREATE PUBLICATION {pub_ident} FOR TABLE {}",
        quoted_tables.join(", ")
    ))
}

/// Renders `CREATE SUBSCRIPTION "<name>" CONNECTION '<conninfo>' PUBLICATION "<pub>" WITH (...)`.
pub fn create_subscription_sql(
    subscription_name: &str,
    conninfo: &str,
    publication_name: &str,
    options: &SubscriptionOptions,
) -> Result<String, ValidationError> {
    if conninfo.trim().is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "subscription conninfo cannot be empty".to_string(),
        ));
    }
    let sub_ident = quote_ident(subscription_name)?;
    let pub_ident = quote_ident(publication_name)?;
    let mut with_opts = vec![
        format!("copy_data = {}", options.copy_data),
        format!("enabled = {}", options.enabled),
    ];
    if let Some(slot) = &options.slot_name {
        with_opts.push(format!("slot_name = {}", quote_sql_string(slot)));
    }
    Ok(format!(
        "CREATE SUBSCRIPTION {sub_ident} CONNECTION {} PUBLICATION {pub_ident} WITH ({})",
        quote_sql_string(conninfo),
        with_opts.join(", ")
    ))
}

/// Returns a query that checks whether every table in `subscription_name` has
/// finished initial copy (`srsubstate = 'r'`) so ParadeDB indexes can be built.
pub fn subscription_bootstrap_status_sql(
    subscription_name: &str,
) -> Result<String, ValidationError> {
    if subscription_name.trim().is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "subscription name cannot be empty".to_string(),
        ));
    }
    Ok(format!(
        "SELECT sr.srrelid::regclass::text AS table_name, sr.srsubstate AS sync_state FROM pg_subscription_rel sr JOIN pg_subscription s ON s.oid = sr.srsubid WHERE s.subname = {}",
        quote_sql_string(subscription_name)
    ))
}

/// Returns a monitoring query for logical replication apply lag on the subscriber.
#[must_use]
pub fn replication_lag_sql() -> &'static str {
    "SELECT subname, pid, received_lsn, latest_end_lsn, pg_wal_lsn_diff(received_lsn, latest_end_lsn) AS apply_lag_bytes, last_msg_send_time, last_msg_receipt_time, latest_end_time FROM pg_stat_subscription ORDER BY subname"
}

/// Ordered checklist for applying schema changes safely under logical replication.
pub const SCHEMA_CHANGE_CHECKLIST: &[&str] = &[
    "1. Apply additive DDL (e.g. ADD COLUMN) on the subscriber BEFORE the publisher.",
    "2. Apply the matching DDL on the publisher.",
    "3. Refresh the publication if new tables were added: ALTER SUBSCRIPTION <name> REFRESH PUBLICATION.",
    "4. Rebuild or create ParadeDB indexes on the subscriber (indexes are never replicated).",
];

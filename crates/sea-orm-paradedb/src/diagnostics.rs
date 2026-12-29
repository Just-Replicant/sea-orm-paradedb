//! Async SeaORM diagnostic, metadata, verification, and `EXPLAIN` helpers for ParadeDB.
//!
//! All helpers accept `&C` where `C: ConnectionTrait` (such as `&DatabaseConnection` or
//! `&DatabaseTransaction`) and require `DbBackend::Postgres`.
//!
//! # Privilege requirements
//!
//! - [`version_info`] calls `pdb.version_info()` and is suitable for unprivileged readiness probes.
//! - [`indexes`] and most metadata inspection functions require `pg_stat_scan_tables` (inherited
//!   by `pg_monitor`). Ordinary application roles often lack that grant.
//! - [`verify_index`] and [`verify_all_indexes`] run operator integrity scans.
//! - [`merge_lock_garbage_collect`] requires table `MAINTAIN` on PostgreSQL 17+ (including
//!   `pg_maintain`) or table ownership on older PostgreSQL versions.
//!
//! ```
//! use sea_orm_paradedb::diagnostics::ExplainPlan;
//!
//! let plan = ExplainPlan {
//!     lines: vec![
//!         "Custom Scan (ParadeDB Base Scan) on mock_items".into(),
//!         "  Exec Method: TopKScanExecState".into(),
//!         "  Scores: true".into(),
//!     ],
//! };
//! plan.assert_top_k_pushdown().unwrap();
//! plan.assert_scores_enabled().unwrap();
//! ```

use sea_orm::{ConnectionTrait, DbBackend, DbErr, QueryResult, Statement};
use sea_query_paradedb::diagnostics as sql;

pub use sea_query_paradedb::diagnostics::{
    DiagnosticQuery, ExplainFormat, ExplainOptions, FN_BACKGROUND_LAYER_SIZES,
    FN_COMBINED_LAYER_SIZES, FN_FIND_CTID, FN_INDEX_CREATED_AT, FN_INDEX_CREATED_BY,
    FN_INDEX_FIELDS, FN_INDEX_INFO, FN_INDEX_SEGMENTS, FN_INDEXES, FN_LAYER_SIZES, FN_MERGE_INFO,
    FN_MERGE_LOCK_GARBAGE_COLLECT, FN_PAGE_INFO, FN_SCHEMA, FN_STORAGE_INFO, FN_SYNONYM_EXPANSION,
    FN_VACUUM_INFO, FN_VECTOR_CLUSTERS, FN_VECTOR_CONFIG, FN_VECTOR_DIMS, FN_VECTOR_ESTIMATOR_INFO,
    FN_VECTOR_INFO, FN_VERIFY_ALL_INDEXES, FN_VERIFY_INDEX, FN_VERSION_INFO, VIEW_INDEX_LAYER_INFO,
    VerifyAllIndexesOptions, VerifyIndexOptions, vector_dims_expr,
};

use crate::error::validation_to_db_err;

/// Row returned by `pdb.indexes()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexSummary {
    /// Schema containing the index.
    pub schemaname: String,
    /// Table the index is built on.
    pub tablename: String,
    /// Index name.
    pub indexname: String,
    /// PostgreSQL OID of the index (`indexrelid::bigint`).
    pub indexrelid: i64,
    /// Number of Tantivy segments.
    pub num_segments: i32,
    /// Total documents across all segments.
    pub total_docs: i64,
}

/// Row returned by `pdb.index_segments(index)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexSegment {
    /// Partition name.
    pub partition_name: String,
    /// Zero-based segment index (usable with `VerifyIndexOptions::segment_ids`).
    pub segment_idx: i32,
    /// Tantivy segment UUID.
    pub segment_id: String,
    /// Live document count.
    pub num_docs: i64,
    /// Deleted document count.
    pub num_deleted: i64,
    /// Maximum document ID in this segment.
    pub max_doc: i64,
}

/// Row returned by `pdb.version_info()`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionInfo {
    /// Installed `pg_search` semantic version.
    pub version: String,
    /// Build mode (e.g. `release` or `debug`).
    pub build_mode: String,
}

/// Row returned by `pdb.verify_index(index, ...)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyCheckResult {
    /// Name of the verification check.
    pub check_name: String,
    /// Whether the check passed.
    pub passed: bool,
    /// Optional diagnostic details.
    pub details: Option<String>,
}

/// Row returned by `pdb.verify_all_indexes(...)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyAllCheckResult {
    /// Schema containing the verified index.
    pub schemaname: String,
    /// Name of the verified index.
    pub indexname: String,
    /// Name of the verification check.
    pub check_name: String,
    /// Whether the check passed.
    pub passed: bool,
    /// Optional diagnostic details.
    pub details: Option<String>,
}

/// Row returned by `pdb.synonym_expansion(synonym_index, query)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SynonymExpansionRow {
    /// Zero-based token position.
    pub position: i32,
    /// Analyzed input token.
    pub token: String,
    /// Expanded synonym alternatives.
    pub alternatives: Vec<String>,
}

/// Row returned by `pdb.vector_config(index, field)`.
///
/// When quantization is disabled, ParadeDB returns `quantized = false` and
/// `NULL` for [`Self::layers`], [`Self::bytes_per_row`], and
/// [`Self::settings_version`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorConfig {
    /// PostgreSQL OID of the index (`index_oid::bigint`).
    pub index_oid: i64,
    /// Whether vector quantization is enabled.
    pub quantized: bool,
    /// Configured quantization layer bit-widths, or `None` when quantization is off.
    pub layers: Option<Vec<i32>>,
    /// Encoded bytes per vector row, or `None` when quantization is off.
    pub bytes_per_row: Option<i32>,
    /// Settings serialization version, or `None` when quantization is off.
    pub settings_version: Option<i32>,
}

/// Row returned by `pdb.storage_info(index)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorageInfoRow {
    /// Metadata storage block number.
    pub block: i64,
    /// Maximum tuple offset on the block.
    pub max_offset: i32,
}

/// Plan lines returned by [`explain`] / [`explain_with`].
///
/// ```
/// use sea_orm_paradedb::diagnostics::ExplainPlan;
///
/// let plan = ExplainPlan {
///     lines: vec![
///         "Limit  (cost=1.00..1.50 rows=5 width=40)".to_string(),
///         "  ->  Custom Scan (ParadeDB Base Scan) on mock_items".to_string(),
///         "        Exec Method: TopKScanExecState".to_string(),
///         "        Scores: true".to_string(),
///     ],
/// };
/// assert!(plan.assert_paradedb_pushdown().is_ok());
/// assert!(plan.assert_top_k_pushdown().is_ok());
/// assert!(plan.assert_scores_enabled().is_ok());
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainPlan {
    /// Ordered `QUERY PLAN` lines returned by PostgreSQL.
    pub lines: Vec<String>,
}

impl ExplainPlan {
    /// Returns all plan lines joined by newlines.
    #[must_use]
    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    /// Returns `true` if the plan contains a ParadeDB `Custom Scan` node
    /// (`ParadeDB Base Scan`, `ParadeDB Join Scan`, or `ParadeDB Aggregate Scan`).
    ///
    /// Accepts both PostgreSQL `EXPLAIN` TEXT and `FORMAT JSON` output.
    #[must_use]
    pub fn uses_paradedb_scan(&self) -> bool {
        self.uses_paradedb_base_scan()
            || self.uses_paradedb_join_scan()
            || self.uses_paradedb_aggregate_scan()
    }

    /// Returns `true` if the plan contains `ParadeDB Base Scan`.
    ///
    /// Matches TEXT (`Custom Scan (ParadeDB Base Scan)`) and JSON
    /// (`"Custom Plan Provider": "ParadeDB Base Scan"`) plans.
    #[must_use]
    pub fn uses_paradedb_base_scan(&self) -> bool {
        if let Some(json) = self.parsed_json() {
            return json_tree_has_string(&json, "Custom Plan Provider", "ParadeDB Base Scan")
                || json_tree_contains(&json, "ParadeDB Base Scan");
        }
        self.text_contains("ParadeDB Base Scan")
    }

    /// Returns `true` if the plan contains `ParadeDB Join Scan`.
    #[must_use]
    pub fn uses_paradedb_join_scan(&self) -> bool {
        if let Some(json) = self.parsed_json() {
            return json_tree_has_string(&json, "Custom Plan Provider", "ParadeDB Join Scan")
                || json_tree_contains(&json, "ParadeDB Join Scan");
        }
        self.text_contains("ParadeDB Join Scan")
    }

    /// Returns `true` if the plan contains `ParadeDB Aggregate Scan`.
    ///
    /// Standalone `pdb.agg` and `pdb.combine_agg` queries push down as
    /// `Custom Scan (ParadeDB Aggregate Scan)` (whereas window facets
    /// `pdb.agg(...) OVER ()` push down as `ParadeDB Base Scan`).
    ///
    /// Matches TEXT (`Custom Scan (ParadeDB Aggregate Scan)`) and JSON
    /// (`"Custom Plan Provider": "ParadeDB Aggregate Scan"`) plans.
    #[must_use]
    pub fn uses_paradedb_aggregate_scan(&self) -> bool {
        if let Some(json) = self.parsed_json() {
            return json_tree_has_string(&json, "Custom Plan Provider", "ParadeDB Aggregate Scan")
                || json_tree_contains(&json, "ParadeDB Aggregate Scan");
        }
        self.text_contains("ParadeDB Aggregate Scan")
    }

    /// Returns `true` if the plan contains a PostgreSQL `Seq Scan` fallback.
    ///
    /// Matches TEXT (`Seq Scan on ...`) and JSON (`"Node Type": "Seq Scan"`) plans.
    #[must_use]
    pub fn uses_seq_scan(&self) -> bool {
        if let Some(json) = self.parsed_json() {
            return json_tree_has_string(&json, "Node Type", "Seq Scan");
        }
        self.lines.iter().any(|line| {
            let trimmed = line.trim_start();
            trimmed.starts_with("Seq Scan") || trimmed.contains("Seq Scan on")
        })
    }

    /// Returns `true` if the plan indicates ParadeDB Top-K pushdown.
    ///
    /// Matches TEXT (`Exec Method: TopKScanExecState`) and JSON
    /// (`"Exec Method": "TopKScanExecState"`) plans. Older plans that used
    /// `Execution` are still accepted.
    #[must_use]
    pub fn uses_top_k(&self) -> bool {
        self.top_k_scan_count() > 0
    }

    /// Counts the number of ParadeDB Top-K scan nodes (`TopKScanExecState`) in the plan.
    ///
    /// Useful for hybrid RRF queries, where both the BM25 branch and the vector branch
    /// must execute with `TopKScanExecState` (`top_k_scan_count() >= 2`).
    #[must_use]
    pub fn top_k_scan_count(&self) -> usize {
        if let Some(json) = self.parsed_json() {
            return json_tree_count_top_k(&json);
        }
        self.lines
            .iter()
            .map(|line| {
                let c = line.matches("TopKScanExecState").count();
                if c > 0 {
                    c
                } else if line.contains("ParadeDB TopK") || line.contains("Exec Method: TopK") {
                    1
                } else {
                    0
                }
            })
            .sum()
    }

    /// Returns `true` if the plan contains a non-Top-K `NormalScanExecState` node.
    #[must_use]
    pub fn uses_normal_scan(&self) -> bool {
        if let Some(json) = self.parsed_json() {
            return json_tree_has_string(&json, "Exec Method", "NormalScanExecState")
                || json_tree_contains(&json, "NormalScanExecState");
        }
        self.text_contains("NormalScanExecState")
    }

    /// Returns `true` if the plan reports `Scores: true` on a ParadeDB scan.
    #[must_use]
    pub fn scores_enabled(&self) -> bool {
        if let Some(json) = self.parsed_json() {
            return json_tree_scores_true(&json);
        }
        self.lines
            .iter()
            .any(|line| line.to_ascii_lowercase().contains("scores: true"))
    }

    fn text_contains(&self, needle: &str) -> bool {
        self.lines.iter().any(|line| line.contains(needle))
    }

    fn parsed_json(&self) -> Option<serde_json::Value> {
        let text = self.text();
        let trimmed = text.trim();
        if !(trimmed.starts_with('[') || trimmed.starts_with('{')) {
            return None;
        }
        serde_json::from_str(trimmed).ok()
    }

    /// Asserts that the plan pushed down to a ParadeDB custom scan without falling
    /// back to a PostgreSQL `Seq Scan`.
    pub fn assert_paradedb_pushdown(&self) -> Result<(), String> {
        if self.uses_seq_scan() {
            return Err(format!(
                "expected ParadeDB Custom Scan pushdown, but plan fell back to Seq Scan:\n{}",
                self.text()
            ));
        }
        if !self.uses_paradedb_scan() {
            return Err(format!(
                "expected ParadeDB Custom Scan in EXPLAIN output, got:\n{}",
                self.text()
            ));
        }
        Ok(())
    }

    /// Asserts ParadeDB Aggregate Scan pushdown (`Custom Scan (ParadeDB Aggregate Scan)`)
    /// without falling back to a PostgreSQL `Seq Scan`.
    pub fn assert_paradedb_aggregate_scan(&self) -> Result<(), String> {
        if self.uses_seq_scan() {
            return Err(format!(
                "expected ParadeDB Aggregate Scan pushdown, but plan fell back to Seq Scan:\n{}",
                self.text()
            ));
        }
        if !self.uses_paradedb_aggregate_scan() {
            return Err(format!(
                "expected ParadeDB Aggregate Scan in EXPLAIN output, got:\n{}",
                self.text()
            ));
        }
        Ok(())
    }

    /// Asserts ParadeDB pushdown with Top-K execution (`TopKScanExecState`).
    pub fn assert_top_k_pushdown(&self) -> Result<(), String> {
        self.assert_paradedb_pushdown()?;
        if !self.uses_top_k() {
            return Err(format!(
                "expected Top-K pushdown (TopKScanExecState) in EXPLAIN output, got:\n{}",
                self.text()
            ));
        }
        Ok(())
    }

    /// Asserts at least `min_count` ParadeDB Top-K scan nodes (`TopKScanExecState`).
    ///
    /// For two-branch hybrid RRF (BM25 + vector), pass `2`. Unlike
    /// [`Self::assert_paradedb_pushdown`], this helper allows a PostgreSQL
    /// `Seq Scan` on the outer hybrid join that fetches projected columns after
    /// the BM25 and vector Top-K branches have already executed.
    pub fn assert_top_k_scan_count(&self, min_count: usize) -> Result<(), String> {
        if !self.uses_paradedb_scan() {
            return Err(format!(
                "expected ParadeDB Custom Scan in EXPLAIN output, got:\n{}",
                self.text()
            ));
        }
        let found = self.top_k_scan_count();
        if found < min_count {
            return Err(format!(
                "expected at least {min_count} TopKScanExecState nodes in EXPLAIN output (found {found}):\n{}",
                self.text()
            ));
        }
        Ok(())
    }

    /// Asserts ParadeDB pushdown with BM25 scoring enabled (`Scores: true`).
    pub fn assert_scores_enabled(&self) -> Result<(), String> {
        self.assert_paradedb_pushdown()?;
        if !self.scores_enabled() {
            return Err(format!(
                "expected Scores: true in EXPLAIN output, got:\n{}",
                self.text()
            ));
        }
        Ok(())
    }
}

fn json_tree_has_string(value: &serde_json::Value, key: &str, expected: &str) -> bool {
    match value {
        serde_json::Value::Object(map) => {
            map.get(key).and_then(serde_json::Value::as_str) == Some(expected)
                || map
                    .values()
                    .any(|child| json_tree_has_string(child, key, expected))
        }
        serde_json::Value::Array(items) => items
            .iter()
            .any(|child| json_tree_has_string(child, key, expected)),
        _ => false,
    }
}

fn json_tree_count_top_k(value: &serde_json::Value) -> usize {
    match value {
        serde_json::Value::String(text) => {
            let c = text.matches("TopKScanExecState").count();
            if c > 0 {
                c
            } else if text.contains("ParadeDB TopK") {
                1
            } else {
                0
            }
        }
        serde_json::Value::Object(map) => map.values().map(json_tree_count_top_k).sum(),
        serde_json::Value::Array(items) => items.iter().map(json_tree_count_top_k).sum(),
        _ => 0,
    }
}

fn json_tree_contains(value: &serde_json::Value, needle: &str) -> bool {
    match value {
        serde_json::Value::String(text) => text.contains(needle),
        serde_json::Value::Object(map) => {
            map.values().any(|child| json_tree_contains(child, needle))
        }
        serde_json::Value::Array(items) => {
            items.iter().any(|child| json_tree_contains(child, needle))
        }
        _ => false,
    }
}

fn json_tree_scores_true(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => {
            let scores_true = match map.get("Scores") {
                Some(serde_json::Value::Bool(true)) => true,
                Some(serde_json::Value::String(text)) => text.eq_ignore_ascii_case("true"),
                _ => false,
            };
            scores_true || map.values().any(json_tree_scores_true)
        }
        serde_json::Value::Array(items) => items.iter().any(json_tree_scores_true),
        _ => false,
    }
}

fn ensure_postgres(backend: DbBackend) -> Result<(), DbErr> {
    if backend != DbBackend::Postgres {
        return Err(DbErr::Custom(format!(
            "ParadeDB diagnostics require PostgreSQL (DbBackend::Postgres), got {backend:?}"
        )));
    }
    Ok(())
}

fn to_statement(query: DiagnosticQuery) -> Statement {
    Statement::from_sql_and_values(DbBackend::Postgres, query.sql, query.values)
}

async fn query_json_rows<C: ConnectionTrait>(
    db: &C,
    query: DiagnosticQuery,
) -> Result<Vec<serde_json::Value>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let rows = db.query_all_raw(to_statement(query)).await?;
    rows.into_iter()
        .map(|row| row.try_get_by_index::<serde_json::Value>(0))
        .collect()
}

fn decode_plan_line(row: &QueryResult) -> Result<String, DbErr> {
    if let Ok(line) = row.try_get_by_index::<String>(0) {
        return Ok(line);
    }
    let val: serde_json::Value = row.try_get_by_index(0)?;
    Ok(val.to_string())
}

/// Runs PostgreSQL `EXPLAIN` on a SeaORM [`Statement`] (preserving bound parameters).
pub async fn explain<C: ConnectionTrait>(
    db: &C,
    statement: Statement,
) -> Result<ExplainPlan, DbErr> {
    explain_with(db, statement, ExplainOptions::default()).await
}

/// Runs PostgreSQL `EXPLAIN (...)` with explicit [`ExplainOptions`] on a SeaORM [`Statement`].
pub async fn explain_with<C: ConnectionTrait>(
    db: &C,
    statement: Statement,
    opts: ExplainOptions,
) -> Result<ExplainPlan, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let explain_sql = sql::explain_sql(&statement.sql, opts).map_err(validation_to_db_err)?;
    let values = statement.values.map(|v| v.0).unwrap_or_default();
    let stmt = Statement::from_sql_and_values(DbBackend::Postgres, explain_sql, values);
    let rows = db.query_all_raw(stmt).await?;
    let lines = rows
        .iter()
        .map(decode_plan_line)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ExplainPlan { lines })
}

/// Lists all ParadeDB indexes in the current database via `pdb.indexes()`.
///
/// Requires `pg_stat_scan_tables` (inherited by `pg_monitor`).
pub async fn indexes<C: ConnectionTrait>(db: &C) -> Result<Vec<IndexSummary>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let rows = db.query_all_raw(to_statement(sql::indexes_query())).await?;
    rows.into_iter()
        .map(|row| {
            Ok(IndexSummary {
                schemaname: row.try_get("", "schemaname")?,
                tablename: row.try_get("", "tablename")?,
                indexname: row.try_get("", "indexname")?,
                indexrelid: row.try_get("", "indexrelid")?,
                num_segments: row.try_get("", "num_segments")?,
                total_docs: row.try_get("", "total_docs")?,
            })
        })
        .collect()
}

/// Inspects the fields, types, and tokenizer settings of an index via `pdb.schema(index)`.
pub async fn schema<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Vec<serde_json::Value>, DbErr> {
    let q = sql::schema_query(index).map_err(validation_to_db_err)?;
    query_json_rows(db, q).await
}

/// Returns the stored field configuration JSON for an index via `pdb.index_fields(index)`.
pub async fn index_fields<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<serde_json::Value, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::index_fields_query(index).map_err(validation_to_db_err)?;
    db.query_one_raw(to_statement(q))
        .await?
        .ok_or_else(|| DbErr::Custom("pdb.index_fields returned no row".to_owned()))?
        .try_get_by_index(0)
}

/// Lists segment-level metadata for one index via `pdb.index_segments(index)`.
pub async fn index_segments<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Vec<IndexSegment>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::index_segments_query(index).map_err(validation_to_db_err)?;
    let rows = db.query_all_raw(to_statement(q)).await?;
    rows.into_iter()
        .map(|row| {
            Ok(IndexSegment {
                partition_name: row.try_get("", "partition_name")?,
                segment_idx: row.try_get("", "segment_idx")?,
                segment_id: row.try_get("", "segment_id")?,
                num_docs: row.try_get("", "num_docs")?,
                num_deleted: row.try_get("", "num_deleted")?,
                max_doc: row.try_get("", "max_doc")?,
            })
        })
        .collect()
}

/// Inspects per-segment visibility, size, and component stats via `pdb.index_info(index, ...)`.
pub async fn index_info<C: ConnectionTrait>(
    db: &C,
    index: &str,
    show_invisible: Option<bool>,
) -> Result<Vec<serde_json::Value>, DbErr> {
    let q = sql::index_info_query(index, show_invisible).map_err(validation_to_db_err)?;
    query_json_rows(db, q).await
}

/// Returns when an index was built as a timestamp string via `pdb.index_created_at(index)`.
///
/// Returns `Ok(None)` for older indexes built before ParadeDB 0.24.2.
pub async fn index_created_at<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Option<String>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::index_created_at_query(index).map_err(validation_to_db_err)?;
    match db.query_one_raw(to_statement(q)).await? {
        Some(row) => row.try_get_by_index(0),
        None => Ok(None),
    }
}

/// Returns the `pg_search` version that built an index via `pdb.index_created_by(index)`.
pub async fn index_created_by<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Option<String>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::index_created_by_query(index).map_err(validation_to_db_err)?;
    match db.query_one_raw(to_statement(q)).await? {
        Some(row) => row.try_get_by_index(0),
        None => Ok(None),
    }
}

/// Returns the installed `pg_search` version and build mode via `pdb.version_info()`.
///
/// Safe for unprivileged readiness probes.
pub async fn version_info<C: ConnectionTrait>(db: &C) -> Result<VersionInfo, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let row = db
        .query_one_raw(to_statement(sql::version_info_query()))
        .await?
        .ok_or_else(|| DbErr::Custom("pdb.version_info returned no row".to_owned()))?;
    Ok(VersionInfo {
        version: row.try_get("", "version")?,
        build_mode: row.try_get("", "build_mode")?,
    })
}

/// Runs structural integrity checks on one ParadeDB index via `pdb.verify_index(index, ...)`.
pub async fn verify_index<C: ConnectionTrait>(
    db: &C,
    index: &str,
    opts: VerifyIndexOptions,
) -> Result<Vec<VerifyCheckResult>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::verify_index_query(index, opts).map_err(validation_to_db_err)?;
    let rows = db.query_all_raw(to_statement(q)).await?;
    rows.into_iter()
        .map(|row| {
            Ok(VerifyCheckResult {
                check_name: row.try_get("", "check_name")?,
                passed: row.try_get("", "passed")?,
                details: row.try_get("", "details")?,
            })
        })
        .collect()
}

/// Runs structural integrity checks across ParadeDB indexes via `pdb.verify_all_indexes(...)`.
pub async fn verify_all_indexes<C: ConnectionTrait>(
    db: &C,
    opts: VerifyAllIndexesOptions,
) -> Result<Vec<VerifyAllCheckResult>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::verify_all_indexes_query(opts).map_err(validation_to_db_err)?;
    let rows = db.query_all_raw(to_statement(q)).await?;
    rows.into_iter()
        .map(|row| {
            Ok(VerifyAllCheckResult {
                schemaname: row.try_get("", "schemaname")?,
                indexname: row.try_get("", "indexname")?,
                check_name: row.try_get("", "check_name")?,
                passed: row.try_get("", "passed")?,
                details: row.try_get("", "details")?,
            })
        })
        .collect()
}

/// Debugs how a synonym index expands a query string via `pdb.synonym_expansion(synonym_index, query)`.
pub async fn synonym_expansion<C: ConnectionTrait>(
    db: &C,
    synonym_index: &str,
    query: &str,
) -> Result<Vec<SynonymExpansionRow>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::synonym_expansion_query(synonym_index, query).map_err(validation_to_db_err)?;
    let rows = db.query_all_raw(to_statement(q)).await?;
    rows.into_iter()
        .map(|row| {
            Ok(SynonymExpansionRow {
                position: row.try_get("", "position")?,
                token: row.try_get("", "token")?,
                alternatives: row.try_get("", "alternatives")?,
            })
        })
        .collect()
}

/// Inspects per-segment vector storage statistics via `pdb.vector_info(index, field)`.
pub async fn vector_info<C: ConnectionTrait>(
    db: &C,
    index: &str,
    field: &str,
) -> Result<Vec<serde_json::Value>, DbErr> {
    let q = sql::vector_info_query(index, field).map_err(validation_to_db_err)?;
    query_json_rows(db, q).await
}

/// Inspects quantization settings for a vector field via `pdb.vector_config(index, field)`.
pub async fn vector_config<C: ConnectionTrait>(
    db: &C,
    index: &str,
    field: &str,
) -> Result<Vec<VectorConfig>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::vector_config_query(index, field).map_err(validation_to_db_err)?;
    let rows = db.query_all_raw(to_statement(q)).await?;
    rows.into_iter()
        .map(|row| {
            Ok(VectorConfig {
                index_oid: row.try_get("", "index_oid")?,
                quantized: row.try_get("", "quantized")?,
                layers: row.try_get("", "layers")?,
                bytes_per_row: row.try_get("", "bytes_per_row")?,
                settings_version: row.try_get("", "settings_version")?,
            })
        })
        .collect()
}

/// Inspects IVF cluster sizes for a vector field via `pdb.vector_clusters(index, field)`.
pub async fn vector_clusters<C: ConnectionTrait>(
    db: &C,
    index: &str,
    field: &str,
) -> Result<Vec<serde_json::Value>, DbErr> {
    let q = sql::vector_clusters_query(index, field).map_err(validation_to_db_err)?;
    query_json_rows(db, q).await
}

/// Measures quantized distance estimator error via `pdb.vector_estimator_info(index, field, queries?)`.
pub async fn vector_estimator_info<C: ConnectionTrait>(
    db: &C,
    index: &str,
    field: &str,
    queries: Option<&[String]>,
) -> Result<Vec<serde_json::Value>, DbErr> {
    let q =
        sql::vector_estimator_info_query(index, field, queries).map_err(validation_to_db_err)?;
    query_json_rows(db, q).await
}

/// Returns the dimension count of a `pdb.vector` literal via `pdb.vector_dims($1::pdb.vector)`.
pub async fn vector_dims<C: ConnectionTrait>(db: &C, vector_literal: &str) -> Result<i32, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::vector_dims_query(vector_literal).map_err(validation_to_db_err)?;
    db.query_one_raw(to_statement(q))
        .await?
        .ok_or_else(|| DbErr::Custom("pdb.vector_dims returned no row".to_owned()))?
        .try_get_by_index(0)
}

/// Inspects active or pending segment merge entries via `pdb.merge_info(index)`.
pub async fn merge_info<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Vec<serde_json::Value>, DbErr> {
    let q = sql::merge_info_query(index).map_err(validation_to_db_err)?;
    query_json_rows(db, q).await
}

/// Inspects segments queued for vacuum cleanup via `pdb.vacuum_info(index)`.
pub async fn vacuum_info<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Vec<serde_json::Value>, DbErr> {
    let q = sql::vacuum_info_query(index).map_err(validation_to_db_err)?;
    query_json_rows(db, q).await
}

fn decode_numeric_array(value: serde_json::Value, fn_name: &str) -> Result<Vec<f64>, DbErr> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let rows = value.as_array().ok_or_else(|| {
        DbErr::Custom(format!(
            "{fn_name} returned a non-array JSON payload: {value}"
        ))
    })?;
    rows.iter()
        .map(|item| {
            item.as_f64()
                .or_else(|| item.as_i64().map(|n| n as f64))
                .or_else(|| item.as_u64().map(|n| n as f64))
                .or_else(|| item.as_str().and_then(|s| s.parse().ok()))
                .ok_or_else(|| {
                    DbErr::Custom(format!(
                        "{fn_name} returned a non-numeric layer size: {item}"
                    ))
                })
        })
        .collect()
}

async fn query_layer_sizes<C: ConnectionTrait>(
    db: &C,
    query: sea_query_paradedb::diagnostics::DiagnosticQuery,
    fn_name: &str,
) -> Result<Vec<f64>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let row = db
        .query_one_raw(to_statement(query))
        .await?
        .ok_or_else(|| DbErr::Custom(format!("{fn_name} returned no row")))?;
    let value: serde_json::Value = row.try_get_by_index(0)?;
    decode_numeric_array(value, fn_name)
}

/// Returns foreground merge layer thresholds via `pdb.layer_sizes(index)`.
pub async fn layer_sizes<C: ConnectionTrait>(db: &C, index: &str) -> Result<Vec<f64>, DbErr> {
    let q = sql::layer_sizes_query(index).map_err(validation_to_db_err)?;
    query_layer_sizes(db, q, "pdb.layer_sizes").await
}

/// Returns background merge layer thresholds via `pdb.background_layer_sizes(index)`.
pub async fn background_layer_sizes<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Vec<f64>, DbErr> {
    let q = sql::background_layer_sizes_query(index).map_err(validation_to_db_err)?;
    query_layer_sizes(db, q, "pdb.background_layer_sizes").await
}

/// Returns combined foreground and background merge layer thresholds via `pdb.combined_layer_sizes(index)`.
pub async fn combined_layer_sizes<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Vec<f64>, DbErr> {
    let q = sql::combined_layer_sizes_query(index).map_err(validation_to_db_err)?;
    query_layer_sizes(db, q, "pdb.combined_layer_sizes").await
}

/// Inspects low-level metadata storage pages via `pdb.storage_info(index)`.
pub async fn storage_info<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Vec<StorageInfoRow>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::storage_info_query(index).map_err(validation_to_db_err)?;
    let rows = db.query_all_raw(to_statement(q)).await?;
    rows.into_iter()
        .map(|row| {
            Ok(StorageInfoRow {
                block: row.try_get("", "block")?,
                max_offset: row.try_get("", "max_offset")?,
            })
        })
        .collect()
}

/// Inspects one low-level metadata storage page via `pdb.page_info(index, blockno)`.
pub async fn page_info<C: ConnectionTrait>(
    db: &C,
    index: &str,
    blockno: i64,
) -> Result<Vec<serde_json::Value>, DbErr> {
    let q = sql::page_info_query(index, blockno).map_err(validation_to_db_err)?;
    query_json_rows(db, q).await
}

/// Finds segment IDs containing a heap tuple identifier via `pdb.find_ctid(index, ctid)`.
pub async fn find_ctid<C: ConnectionTrait>(
    db: &C,
    index: &str,
    ctid: &str,
) -> Result<Vec<String>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::find_ctid_query(index, ctid).map_err(validation_to_db_err)?;
    let row = db
        .query_one_raw(to_statement(q))
        .await?
        .ok_or_else(|| DbErr::Custom("pdb.find_ctid returned no row".to_owned()))?;
    Ok(row
        .try_get_by_index::<Option<Vec<String>>>(0)?
        .unwrap_or_default())
}

/// Clears stale merge-lock entries and returns affected backend PIDs via
/// `pdb.merge_lock_garbage_collect(index)`.
///
/// Requires table `MAINTAIN` on PostgreSQL 17+ (including `pg_maintain`) or table ownership
/// on older PostgreSQL versions.
pub async fn merge_lock_garbage_collect<C: ConnectionTrait>(
    db: &C,
    index: &str,
) -> Result<Vec<i32>, DbErr> {
    ensure_postgres(db.get_database_backend())?;
    let q = sql::merge_lock_garbage_collect_query(index).map_err(validation_to_db_err)?;
    let rows = db.query_all_raw(to_statement(q)).await?;
    rows.into_iter()
        .map(|row| row.try_get_by_index::<i32>(0))
        .collect()
}

/// Reads the `pdb.index_layer_info` view grouping segments into foreground and background layers.
pub async fn index_layer_info<C: ConnectionTrait>(db: &C) -> Result<Vec<serde_json::Value>, DbErr> {
    query_json_rows(db, sql::index_layer_info_query()).await
}

impl ExplainPlan {
    /// Parses the `Vector Search` metrics group from an `EXPLAIN (ANALYZE, VERBOSE)` plan.
    #[must_use]
    pub fn vector_metrics(&self) -> crate::vector::VectorExplainMetrics {
        crate::vector::VectorExplainMetrics::parse_from_explain(&self.lines.join("\n"))
    }

    /// Asserts that a chunked vector search plan uses `ParadeDB Aggregate Scan` with
    /// `distinct_by=<column>`.
    pub fn assert_distinct_by(&self, column: &str) -> Result<(), crate::error::ParadeDbError> {
        let expected = format!("distinct_by={column}");
        let has_agg = self.lines.join("\n").contains("ParadeDB Aggregate Scan")
            || self.lines.join("\n").contains("Custom Scan");
        if !has_agg || !self.lines.join("\n").contains(&expected) {
            return Err(crate::error::ParadeDbError::Validation(
                crate::error::ValidationError::InvalidChunkSearchConfig(format!(
                    "expected ParadeDB Aggregate Scan with {expected:?} in EXPLAIN plan:\n{}",
                    self.lines.join("\n")
                )),
            ));
        }
        Ok(())
    }

    /// Asserts that a Citus-distributed ParadeDB query uses `Citus Adaptive` and
    /// per-shard `ParadeDB Base Scan`.
    pub fn assert_citus_paradedb(&self) -> Result<(), crate::error::ParadeDbError> {
        crate::citus::assert_citus_explain(&self.lines.join("\n"))
            .map_err(crate::error::ParadeDbError::from)
    }
}

/// Executes the lightweight ParadeDB readiness probe (`SELECT pdb.version_info()`).
///
/// Safe to run through transaction-mode poolers such as PgDog.
pub async fn readiness_check<C: ConnectionTrait>(
    db: &C,
) -> Result<bool, crate::error::ParadeDbError> {
    let row = db
        .query_one_raw(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            sea_query_paradedb::diagnostics::readiness_probe_sql().to_string(),
        ))
        .await?;
    Ok(row.is_some())
}

//! Pure SQL query builders for ParadeDB diagnostic, metadata, verification, and `EXPLAIN` functions.
//!
//! All builders validate arguments and bind user-supplied strings as PostgreSQL parameters
//! (`$1`, `$2`, ...). Async execution helpers live in `sea_orm_paradedb::diagnostics`.
//!
//! # Privilege notes
//!
//! - `pdb.version_info()` is safe for unprivileged readiness probes.
//! - `pdb.indexes()` and most metadata functions require `pg_stat_scan_tables` (inherited by
//!   `pg_monitor`); ordinary application roles often lack that grant.
//! - `pdb.verify_index` and `pdb.verify_all_indexes` are operator integrity scans.
//! - `pdb.merge_lock_garbage_collect` requires table `MAINTAIN` on PostgreSQL 17+ (including
//!   `pg_maintain`) or table ownership on older PostgreSQL versions.
//!
//! ```
//! use sea_query_paradedb::diagnostics::{self, ExplainOptions, VerifyIndexOptions};
//!
//! let explain = diagnostics::explain_sql(
//!     "SELECT id FROM mock_items WHERE description ||| 'shoes'",
//!     ExplainOptions::default().analyze(true).verbose(true),
//! ).unwrap();
//! assert!(explain.starts_with("EXPLAIN (ANALYZE, VERBOSE) SELECT"));
//!
//! let verify = diagnostics::verify_index_query("search_idx", VerifyIndexOptions::default()).unwrap();
//! assert!(verify.sql.contains("pdb.verify_index"));
//! ```

use sea_query::{Expr, Value};

use crate::error::ValidationError;

/// ParadeDB list-indexes function (`pdb.indexes`).
pub const FN_INDEXES: &str = "pdb.indexes";
/// ParadeDB index schema inspection function (`pdb.schema`).
pub const FN_SCHEMA: &str = "pdb.schema";
/// ParadeDB stored field configuration function (`pdb.index_fields`).
pub const FN_INDEX_FIELDS: &str = "pdb.index_fields";
/// ParadeDB segment metadata function (`pdb.index_segments`).
pub const FN_INDEX_SEGMENTS: &str = "pdb.index_segments";
/// ParadeDB per-segment visibility/component stats function (`pdb.index_info`).
pub const FN_INDEX_INFO: &str = "pdb.index_info";
/// ParadeDB index creation timestamp function (`pdb.index_created_at`).
pub const FN_INDEX_CREATED_AT: &str = "pdb.index_created_at";
/// ParadeDB index creator `pg_search` version function (`pdb.index_created_by`).
pub const FN_INDEX_CREATED_BY: &str = "pdb.index_created_by";
/// ParadeDB installed `pg_search` version function (`pdb.version_info`).
pub const FN_VERSION_INFO: &str = "pdb.version_info";
/// ParadeDB single-index integrity verification function (`pdb.verify_index`).
pub const FN_VERIFY_INDEX: &str = "pdb.verify_index";
/// ParadeDB database-wide integrity verification function (`pdb.verify_all_indexes`).
pub const FN_VERIFY_ALL_INDEXES: &str = "pdb.verify_all_indexes";
/// ParadeDB synonym expansion debugging function (`pdb.synonym_expansion`).
pub const FN_SYNONYM_EXPANSION: &str = "pdb.synonym_expansion";
/// ParadeDB per-segment vector storage statistics function (`pdb.vector_info`).
pub const FN_VECTOR_INFO: &str = "pdb.vector_info";
/// ParadeDB vector quantization config inspection function (`pdb.vector_config`).
pub const FN_VECTOR_CONFIG: &str = "pdb.vector_config";
/// ParadeDB IVF cluster size inspection function (`pdb.vector_clusters`).
pub const FN_VECTOR_CLUSTERS: &str = "pdb.vector_clusters";
/// ParadeDB quantized distance estimator error function (`pdb.vector_estimator_info`).
pub const FN_VECTOR_ESTIMATOR_INFO: &str = "pdb.vector_estimator_info";
/// ParadeDB vector dimension function (`pdb.vector_dims`).
pub const FN_VECTOR_DIMS: &str = "pdb.vector_dims";
/// ParadeDB active/pending segment merge inspection function (`pdb.merge_info`).
pub const FN_MERGE_INFO: &str = "pdb.merge_info";
/// ParadeDB vacuum-queued segments inspection function (`pdb.vacuum_info`).
pub const FN_VACUUM_INFO: &str = "pdb.vacuum_info";
/// ParadeDB foreground merge layer thresholds function (`pdb.layer_sizes`).
pub const FN_LAYER_SIZES: &str = "pdb.layer_sizes";
/// ParadeDB background merge layer thresholds function (`pdb.background_layer_sizes`).
pub const FN_BACKGROUND_LAYER_SIZES: &str = "pdb.background_layer_sizes";
/// ParadeDB combined merge layer thresholds function (`pdb.combined_layer_sizes`).
pub const FN_COMBINED_LAYER_SIZES: &str = "pdb.combined_layer_sizes";
/// ParadeDB low-level metadata storage pages function (`pdb.storage_info`).
pub const FN_STORAGE_INFO: &str = "pdb.storage_info";
/// ParadeDB single metadata storage page inspection function (`pdb.page_info`).
pub const FN_PAGE_INFO: &str = "pdb.page_info";
/// ParadeDB heap tuple segment lookup function (`pdb.find_ctid`).
pub const FN_FIND_CTID: &str = "pdb.find_ctid";
/// ParadeDB stale merge-lock garbage collection function (`pdb.merge_lock_garbage_collect`).
pub const FN_MERGE_LOCK_GARBAGE_COLLECT: &str = "pdb.merge_lock_garbage_collect";
/// ParadeDB view grouping index segments into foreground and background merge layers.
pub const VIEW_INDEX_LAYER_INFO: &str = "pdb.index_layer_info";

/// Parameterized PostgreSQL diagnostic query ready to execute on any PostgreSQL driver.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagnosticQuery {
    /// SQL statement with PostgreSQL `$1`, `$2`, ... placeholders.
    pub sql: String,
    /// Ordered parameter values corresponding to `$1`, `$2`, ....
    pub values: Vec<Value>,
}

/// Options for `pdb.verify_index(index, ...)`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VerifyIndexOptions {
    /// Check that every visible heap tuple in the table is indexed (ParadeDB default `false`).
    pub heapallindexed: Option<bool>,
    /// Fraction of rows to verify (`0.0..=1.0`). `None` verifies all rows.
    pub sample_rate: Option<f64>,
    /// Emit PostgreSQL progress messages (ParadeDB default `false`).
    pub report_progress: Option<bool>,
    /// Emit detailed segment-level progress and resume hints (ParadeDB default `false`).
    pub verbose: Option<bool>,
    /// Stop verification on the first error found (ParadeDB default `false`).
    pub on_error_stop: Option<bool>,
    /// Specific segment indices to verify. `None` verifies all segments.
    pub segment_ids: Option<Vec<i32>>,
}

impl VerifyIndexOptions {
    /// Sets `heapallindexed => enabled`.
    #[must_use]
    pub const fn heapallindexed(mut self, enabled: bool) -> Self {
        self.heapallindexed = Some(enabled);
        self
    }

    /// Sets `sample_rate => rate` (must be finite and within `0.0..=1.0`).
    #[must_use]
    pub const fn sample_rate(mut self, rate: f64) -> Self {
        self.sample_rate = Some(rate);
        self
    }

    /// Sets `report_progress => enabled`.
    #[must_use]
    pub const fn report_progress(mut self, enabled: bool) -> Self {
        self.report_progress = Some(enabled);
        self
    }

    /// Sets `verbose => enabled`.
    #[must_use]
    pub const fn verbose(mut self, enabled: bool) -> Self {
        self.verbose = Some(enabled);
        self
    }

    /// Sets `on_error_stop => enabled`.
    #[must_use]
    pub const fn on_error_stop(mut self, enabled: bool) -> Self {
        self.on_error_stop = Some(enabled);
        self
    }

    /// Sets `segment_ids => $param`.
    #[must_use]
    pub fn segment_ids(mut self, ids: impl IntoIterator<Item = i32>) -> Self {
        self.segment_ids = Some(ids.into_iter().collect());
        self
    }

    /// Validates `sample_rate` and other verification options.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_sample_rate(self.sample_rate)
    }
}

/// Options for `pdb.verify_all_indexes(...)`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct VerifyAllIndexesOptions {
    /// SQL `LIKE` pattern filtering schema names (e.g. `"public"` or `"app_%"`).
    pub schema_pattern: Option<String>,
    /// SQL `LIKE` pattern filtering index names (e.g. `"search_%"`).
    pub index_pattern: Option<String>,
    /// Check that every visible heap tuple in each table is indexed.
    pub heapallindexed: Option<bool>,
    /// Fraction of rows to verify (`0.0..=1.0`). `None` verifies all rows.
    pub sample_rate: Option<f64>,
    /// Emit PostgreSQL progress messages.
    pub report_progress: Option<bool>,
    /// Stop verification on the first error found.
    pub on_error_stop: Option<bool>,
}

impl VerifyAllIndexesOptions {
    /// Sets `schema_pattern => $param`.
    #[must_use]
    pub fn schema_pattern(mut self, pattern: impl Into<String>) -> Self {
        self.schema_pattern = Some(pattern.into());
        self
    }

    /// Sets `index_pattern => $param`.
    #[must_use]
    pub fn index_pattern(mut self, pattern: impl Into<String>) -> Self {
        self.index_pattern = Some(pattern.into());
        self
    }

    /// Sets `heapallindexed => enabled`.
    #[must_use]
    pub const fn heapallindexed(mut self, enabled: bool) -> Self {
        self.heapallindexed = Some(enabled);
        self
    }

    /// Sets `sample_rate => rate` (must be finite and within `0.0..=1.0`).
    #[must_use]
    pub const fn sample_rate(mut self, rate: f64) -> Self {
        self.sample_rate = Some(rate);
        self
    }

    /// Sets `report_progress => enabled`.
    #[must_use]
    pub const fn report_progress(mut self, enabled: bool) -> Self {
        self.report_progress = Some(enabled);
        self
    }

    /// Sets `on_error_stop => enabled`.
    #[must_use]
    pub const fn on_error_stop(mut self, enabled: bool) -> Self {
        self.on_error_stop = Some(enabled);
        self
    }

    /// Validates `sample_rate` and other verification options.
    pub fn validate(&self) -> Result<(), ValidationError> {
        validate_sample_rate(self.sample_rate)
    }
}

/// Output format for PostgreSQL `EXPLAIN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExplainFormat {
    /// Standard human-readable text plan.
    #[default]
    Text,
    /// Structured JSON plan (`FORMAT JSON`).
    Json,
}

/// Options for PostgreSQL `EXPLAIN`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExplainOptions {
    /// Execute the statement and include actual timings (`ANALYZE`).
    pub analyze: bool,
    /// Include buffer usage statistics (`BUFFERS`, typically paired with `analyze`).
    pub buffers: bool,
    /// Include estimated startup/total costs (`COSTS true/false`).
    pub costs: Option<bool>,
    /// Include additional output column and schema details (`VERBOSE`).
    pub verbose: bool,
    /// Plan output format (`TEXT` or `JSON`).
    pub format: ExplainFormat,
}

impl ExplainOptions {
    /// Enables `ANALYZE`.
    #[must_use]
    pub const fn analyze(mut self, enabled: bool) -> Self {
        self.analyze = enabled;
        self
    }

    /// Enables `BUFFERS`.
    #[must_use]
    pub const fn buffers(mut self, enabled: bool) -> Self {
        self.buffers = enabled;
        self
    }

    /// Sets `COSTS true` or `COSTS false`.
    #[must_use]
    pub const fn costs(mut self, enabled: bool) -> Self {
        self.costs = Some(enabled);
        self
    }

    /// Enables `VERBOSE`.
    #[must_use]
    pub const fn verbose(mut self, enabled: bool) -> Self {
        self.verbose = enabled;
        self
    }

    /// Sets `FORMAT TEXT` or `FORMAT JSON`.
    #[must_use]
    pub const fn format(mut self, format: ExplainFormat) -> Self {
        self.format = format;
        self
    }

    /// Validates `EXPLAIN` option combinations supported on PostgreSQL 15–17.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.buffers && !self.analyze {
            return Err(ValidationError::ExplainBuffersRequireAnalyze);
        }
        Ok(())
    }
}

/// Builds `EXPLAIN [(options)] <statement_sql>` for inspecting ParadeDB Custom Scan pushdown.
pub fn explain_sql(statement_sql: &str, opts: ExplainOptions) -> Result<String, ValidationError> {
    opts.validate()?;
    let trimmed = statement_sql.trim().trim_end_matches(';').trim();
    if trimmed.is_empty() {
        return Err(ValidationError::EmptyDiagnosticTarget("statement"));
    }
    if starts_with_explain(trimmed) {
        return Err(ValidationError::ExplainStatementAlreadyExplained);
    }
    if has_multiple_statements(trimmed) {
        return Err(ValidationError::ExplainMultipleStatements);
    }

    let mut flags = Vec::new();
    if opts.analyze {
        flags.push("ANALYZE");
    }
    if opts.buffers {
        flags.push("BUFFERS");
    }
    if let Some(costs) = opts.costs {
        flags.push(if costs { "COSTS true" } else { "COSTS false" });
    }
    if opts.verbose {
        flags.push("VERBOSE");
    }
    if opts.format == ExplainFormat::Json {
        flags.push("FORMAT JSON");
    }

    if flags.is_empty() {
        Ok(format!("EXPLAIN {trimmed}"))
    } else {
        Ok(format!("EXPLAIN ({}) {trimmed}", flags.join(", ")))
    }
}

/// Builds `SELECT schemaname, tablename, indexname, indexrelid::bigint AS indexrelid, num_segments, total_docs FROM pdb.indexes()`.
#[must_use]
pub fn indexes_query() -> DiagnosticQuery {
    DiagnosticQuery {
        sql: format!(
            "SELECT schemaname, tablename, indexname, indexrelid::bigint AS indexrelid, num_segments, total_docs FROM {FN_INDEXES}()"
        ),
        values: Vec::new(),
    }
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.schema($1::regclass) AS t`.
pub fn schema_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb(t) AS row FROM {FN_SCHEMA}($1::regclass) AS t"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT pdb.index_fields($1::regclass)`.
pub fn index_fields_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT {FN_INDEX_FIELDS}($1::regclass)"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT partition_name, segment_idx, segment_id, num_docs, num_deleted, max_doc FROM pdb.index_segments($1::regclass)`.
pub fn index_segments_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!(
            "SELECT partition_name, segment_idx, segment_id, num_docs, num_deleted, max_doc FROM {FN_INDEX_SEGMENTS}($1::regclass)"
        ),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.index_info($1::regclass[, show_invisible => $2]) AS t`.
pub fn index_info_query(
    index: &str,
    show_invisible: Option<bool>,
) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    match show_invisible {
        Some(flag) => Ok(DiagnosticQuery {
            sql: format!(
                "SELECT to_jsonb(t) AS row FROM {FN_INDEX_INFO}($1::regclass, show_invisible => $2) AS t"
            ),
            values: vec![Value::from(index), Value::from(flag)],
        }),
        None => Ok(DiagnosticQuery {
            sql: format!("SELECT to_jsonb(t) AS row FROM {FN_INDEX_INFO}($1::regclass) AS t"),
            values: vec![Value::from(index)],
        }),
    }
}

/// Builds `SELECT pdb.index_created_at($1::regclass)::text`.
pub fn index_created_at_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT {FN_INDEX_CREATED_AT}($1::regclass)::text"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT pdb.index_created_by($1::regclass)`.
pub fn index_created_by_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT {FN_INDEX_CREATED_BY}($1::regclass)"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT version, build_mode FROM pdb.version_info()`.
#[must_use]
pub fn version_info_query() -> DiagnosticQuery {
    DiagnosticQuery {
        sql: format!("SELECT version, build_mode FROM {FN_VERSION_INFO}()"),
        values: Vec::new(),
    }
}

/// Builds `SELECT check_name, passed, details FROM pdb.verify_index($1::regclass, ...)`.
pub fn verify_index_query(
    index: &str,
    opts: VerifyIndexOptions,
) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    opts.validate()?;

    let mut args = vec!["$1::regclass".to_owned()];
    let mut values: Vec<Value> = vec![Value::from(index)];

    if let Some(v) = opts.heapallindexed {
        values.push(Value::from(v));
        args.push(format!("heapallindexed => ${}", values.len()));
    }
    if let Some(v) = opts.sample_rate {
        values.push(Value::from(v));
        args.push(format!("sample_rate => ${}", values.len()));
    }
    if let Some(v) = opts.report_progress {
        values.push(Value::from(v));
        args.push(format!("report_progress => ${}", values.len()));
    }
    if let Some(v) = opts.verbose {
        values.push(Value::from(v));
        args.push(format!("verbose => ${}", values.len()));
    }
    if let Some(v) = opts.on_error_stop {
        values.push(Value::from(v));
        args.push(format!("on_error_stop => ${}", values.len()));
    }
    if let Some(ids) = opts.segment_ids {
        values.push(Value::from(ids));
        args.push(format!("segment_ids => ${}", values.len()));
    }

    Ok(DiagnosticQuery {
        sql: format!(
            "SELECT check_name, passed, details FROM {FN_VERIFY_INDEX}({})",
            args.join(", ")
        ),
        values,
    })
}

/// Builds `SELECT schemaname, indexname, check_name, passed, details FROM pdb.verify_all_indexes(...)`.
pub fn verify_all_indexes_query(
    opts: VerifyAllIndexesOptions,
) -> Result<DiagnosticQuery, ValidationError> {
    opts.validate()?;

    let mut args = Vec::new();
    let mut values: Vec<Value> = Vec::new();

    if let Some(pat) = opts.schema_pattern {
        values.push(Value::from(pat));
        args.push(format!("schema_pattern => ${}", values.len()));
    }
    if let Some(pat) = opts.index_pattern {
        values.push(Value::from(pat));
        args.push(format!("index_pattern => ${}", values.len()));
    }
    if let Some(v) = opts.heapallindexed {
        values.push(Value::from(v));
        args.push(format!("heapallindexed => ${}", values.len()));
    }
    if let Some(v) = opts.sample_rate {
        values.push(Value::from(v));
        args.push(format!("sample_rate => ${}", values.len()));
    }
    if let Some(v) = opts.report_progress {
        values.push(Value::from(v));
        args.push(format!("report_progress => ${}", values.len()));
    }
    if let Some(v) = opts.on_error_stop {
        values.push(Value::from(v));
        args.push(format!("on_error_stop => ${}", values.len()));
    }

    Ok(DiagnosticQuery {
        sql: format!(
            "SELECT schemaname, indexname, check_name, passed, details FROM {FN_VERIFY_ALL_INDEXES}({})",
            args.join(", ")
        ),
        values,
    })
}

/// Builds `SELECT position, token, alternatives FROM pdb.synonym_expansion($1::regclass, $2)`.
pub fn synonym_expansion_query(
    synonym_index: &str,
    query: &str,
) -> Result<DiagnosticQuery, ValidationError> {
    let synonym_index = require_non_empty("synonym_index", synonym_index)?;
    let query = require_non_empty("query", query)?;
    Ok(DiagnosticQuery {
        sql: format!(
            "SELECT position, token, alternatives FROM {FN_SYNONYM_EXPANSION}($1::regclass, $2)"
        ),
        values: vec![Value::from(synonym_index), Value::from(query)],
    })
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.vector_info($1::regclass, $2) AS t`.
pub fn vector_info_query(index: &str, field: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    let field = require_non_empty("field", field)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb(t) AS row FROM {FN_VECTOR_INFO}($1::regclass, $2) AS t"),
        values: vec![Value::from(index), Value::from(field)],
    })
}

/// Builds `SELECT index_oid::bigint AS index_oid, quantized, layers, bytes_per_row, settings_version FROM pdb.vector_config($1::regclass, $2)`.
pub fn vector_config_query(index: &str, field: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    let field = require_non_empty("field", field)?;
    Ok(DiagnosticQuery {
        sql: format!(
            "SELECT index_oid::bigint AS index_oid, quantized, layers, bytes_per_row, settings_version FROM {FN_VECTOR_CONFIG}($1::regclass, $2)"
        ),
        values: vec![Value::from(index), Value::from(field)],
    })
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.vector_clusters($1::regclass, $2) AS t`.
pub fn vector_clusters_query(index: &str, field: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    let field = require_non_empty("field", field)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb(t) AS row FROM {FN_VECTOR_CLUSTERS}($1::regclass, $2) AS t"),
        values: vec![Value::from(index), Value::from(field)],
    })
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.vector_estimator_info($1::regclass, $2[, $3::text[]::pdb.vector[]]) AS t`.
///
/// Each element in `queries` is a PostgreSQL `pdb.vector` text representation such as `"[0.1,0.2,0.3]"`.
pub fn vector_estimator_info_query(
    index: &str,
    field: &str,
    queries: Option<&[String]>,
) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    let field = require_non_empty("field", field)?;
    match queries {
        Some(qs) => {
            if qs.iter().any(|q| q.trim().is_empty()) {
                return Err(ValidationError::EmptyDiagnosticTarget("queries"));
            }
            Ok(DiagnosticQuery {
                sql: format!(
                    "SELECT to_jsonb(t) AS row FROM {FN_VECTOR_ESTIMATOR_INFO}($1::regclass, $2, $3::text[]::pdb.vector[]) AS t"
                ),
                values: vec![
                    Value::from(index),
                    Value::from(field),
                    Value::from(qs.to_vec()),
                ],
            })
        }
        None => Ok(DiagnosticQuery {
            sql: format!(
                "SELECT to_jsonb(t) AS row FROM {FN_VECTOR_ESTIMATOR_INFO}($1::regclass, $2) AS t"
            ),
            values: vec![Value::from(index), Value::from(field)],
        }),
    }
}

/// Builds `SELECT pdb.vector_dims($1::pdb.vector)` for a `pdb.vector` text literal such as `"[1,2,3]"`.
pub fn vector_dims_query(vector_literal: &str) -> Result<DiagnosticQuery, ValidationError> {
    let vector_literal = require_non_empty("vector", vector_literal)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT {FN_VECTOR_DIMS}($1::pdb.vector)"),
        values: vec![Value::from(vector_literal)],
    })
}

/// Emits `pdb.vector_dims(expr)` for use inside a SeaQuery `SELECT` expression.
#[must_use]
pub fn vector_dims_expr(expr: Expr) -> Expr {
    Expr::cust_with_exprs(format!("{FN_VECTOR_DIMS}($1)"), [expr])
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.merge_info($1::regclass) AS t`.
pub fn merge_info_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb(t) AS row FROM {FN_MERGE_INFO}($1::regclass) AS t"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.vacuum_info($1::regclass) AS t`.
pub fn vacuum_info_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb(t) AS row FROM {FN_VACUUM_INFO}($1::regclass) AS t"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT to_jsonb(pdb.layer_sizes($1::regclass))`.
pub fn layer_sizes_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb({FN_LAYER_SIZES}($1::regclass))"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT to_jsonb(pdb.background_layer_sizes($1::regclass))`.
pub fn background_layer_sizes_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb({FN_BACKGROUND_LAYER_SIZES}($1::regclass))"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT to_jsonb(pdb.combined_layer_sizes($1::regclass))`.
pub fn combined_layer_sizes_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb({FN_COMBINED_LAYER_SIZES}($1::regclass))"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT block, max_offset FROM pdb.storage_info($1::regclass)`.
pub fn storage_info_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT block, max_offset FROM {FN_STORAGE_INFO}($1::regclass)"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.page_info($1::regclass, $2) AS t`.
pub fn page_info_query(index: &str, blockno: i64) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    if blockno < 0 {
        return Err(ValidationError::InvalidBlockNumber(blockno));
    }
    Ok(DiagnosticQuery {
        sql: format!("SELECT to_jsonb(t) AS row FROM {FN_PAGE_INFO}($1::regclass, $2) AS t"),
        values: vec![Value::from(index), Value::from(blockno)],
    })
}

/// Builds `SELECT pdb.find_ctid($1::regclass, $2::tid)`.
///
/// `ctid` must have PostgreSQL `tid` format `"(block,offset)"`, e.g. `"(0,1)"`.
pub fn find_ctid_query(index: &str, ctid: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    let trimmed = ctid.trim();
    validate_ctid(trimmed)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT {FN_FIND_CTID}($1::regclass, $2::tid)"),
        values: vec![Value::from(index), Value::from(trimmed.to_owned())],
    })
}

/// Builds `SELECT pid FROM pdb.merge_lock_garbage_collect($1::regclass) AS pid`.
pub fn merge_lock_garbage_collect_query(index: &str) -> Result<DiagnosticQuery, ValidationError> {
    let index = require_non_empty("index", index)?;
    Ok(DiagnosticQuery {
        sql: format!("SELECT pid FROM {FN_MERGE_LOCK_GARBAGE_COLLECT}($1::regclass) AS pid"),
        values: vec![Value::from(index)],
    })
}

/// Builds `SELECT to_jsonb(t) AS row FROM pdb.index_layer_info AS t`.
#[must_use]
pub fn index_layer_info_query() -> DiagnosticQuery {
    DiagnosticQuery {
        sql: format!("SELECT to_jsonb(t) AS row FROM {VIEW_INDEX_LAYER_INFO} AS t"),
        values: Vec::new(),
    }
}

fn starts_with_explain(sql: &str) -> bool {
    sql.get(..7)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("EXPLAIN"))
        && sql
            .as_bytes()
            .get(7)
            .is_none_or(|b| !b.is_ascii_alphanumeric() && *b != b'_')
}

fn has_multiple_statements(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' | b'"' => {
                let quote = bytes[i];
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == quote {
                        if i + 1 < bytes.len() && bytes[i + 1] == quote {
                            i += 2;
                        } else {
                            i += 1;
                            break;
                        }
                    } else {
                        i += 1;
                    }
                }
            }
            b';' => {
                if sql[i + 1..].chars().any(|c| !c.is_whitespace()) {
                    return true;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    false
}

fn require_non_empty(arg: &'static str, value: &str) -> Result<String, ValidationError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        Err(ValidationError::EmptyDiagnosticTarget(arg))
    } else {
        Ok(trimmed.to_owned())
    }
}

fn validate_sample_rate(sample_rate: Option<f64>) -> Result<(), ValidationError> {
    if let Some(rate) = sample_rate
        && (!rate.is_finite() || !(0.0..=1.0).contains(&rate))
    {
        return Err(ValidationError::InvalidSampleRate(rate));
    }
    Ok(())
}

fn validate_ctid(ctid: &str) -> Result<(), ValidationError> {
    let inner = ctid
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .ok_or_else(|| ValidationError::InvalidCtid(ctid.to_owned()))?;
    let (block, offset) = inner
        .split_once(',')
        .ok_or_else(|| ValidationError::InvalidCtid(ctid.to_owned()))?;
    if block.is_empty()
        || offset.is_empty()
        || !block.bytes().all(|b| b.is_ascii_digit())
        || !offset.bytes().all(|b| b.is_ascii_digit())
        || block.parse::<u32>().is_err()
        || offset.parse::<u16>().is_err()
    {
        return Err(ValidationError::InvalidCtid(ctid.to_owned()));
    }
    Ok(())
}

/// Lightweight readiness probe query: `SELECT pdb.version_info()`.
///
/// Safe to run through a transaction-mode connection pooler such as PgDog.
/// Note: concurrent index builds (`CREATE INDEX CONCURRENTLY` / `REINDEX CONCURRENTLY`)
/// still require a session-mode connection.
#[must_use]
pub fn readiness_probe_sql() -> &'static str {
    "SELECT pdb.version_info()"
}

/// Alias for [`readiness_probe_sql`] documented for PgDog transaction-pooler readiness.
#[must_use]
pub fn pgdog_readiness_sql() -> &'static str {
    readiness_probe_sql()
}

/// Returns a query against `pg_stat_progress_create_index` to monitor concurrent
/// ParadeDB index rebuilds from a second connection.
pub fn index_progress_sql(index_name: Option<&str>) -> Result<String, ValidationError> {
    let base = "SELECT p.pid, p.relid::regclass::text AS table_name, p.index_relid::regclass::text AS index_name, p.command, p.phase, p.blocks_total, p.blocks_done, p.tuples_total, p.tuples_done FROM pg_stat_progress_create_index p";
    if let Some(name) = index_name {
        let trimmed = require_non_empty("index_name", name)?;
        let quoted = crate::tokenizer::quote_sql_string(&trimmed);
        Ok(format!(
            "{base} JOIN pg_class c ON c.oid = p.index_relid WHERE c.relname = {quoted}"
        ))
    } else {
        Ok(base.to_string())
    }
}

/// Generates `GRANT` statements for ParadeDB diagnostics & maintenance roles
/// (`pg_stat_scan_tables`, `pg_monitor`, and `MAINTAIN` on the target table).
pub fn grant_diagnostics_sql(
    role: &str,
    table: Option<&str>,
) -> Result<Vec<String>, ValidationError> {
    let role = require_non_empty("role", role)?;
    let q_role = format!("\"{}\"", role.replace('"', "\"\""));
    let mut stmts = vec![
        format!("GRANT pg_stat_scan_tables TO {q_role}"),
        format!("GRANT pg_monitor TO {q_role}"),
    ];
    if let Some(tbl) = table {
        let tbl = require_non_empty("table", tbl)?;
        let q_tbl = format!("\"{}\"", tbl.replace('"', "\"\""));
        stmts.push(format!("GRANT MAINTAIN ON TABLE {q_tbl} TO {q_role}"));
    }
    Ok(stmts)
}

/// Renders `VACUUM (ANALYZE) "<table>"` for clearing dead tuples after bulk deletes
/// in BM25 score-sensitive workflows.
pub fn vacuum_analyze_sql(table: &str) -> Result<String, ValidationError> {
    let tbl = require_non_empty("table", table)?;
    let q_tbl = format!("\"{}\"", tbl.replace('"', "\"\""));
    Ok(format!("VACUUM (ANALYZE) {q_tbl}"))
}

/// Renders `SELECT pdb.merge_lock_garbage_collect()`.
#[must_use]
pub fn merge_lock_gc_sql() -> &'static str {
    "SELECT pdb.merge_lock_garbage_collect()"
}

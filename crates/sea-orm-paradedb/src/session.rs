//! Session-scoped ParadeDB GUC helpers, exact brute-force vector search,
//! `recall_at_k` measurement, vector type capability probes, and version probes.
//!
//! ```
//! use sea_orm_paradedb::session::recall_at_k;
//!
//! let exact = vec![1_i64, 2, 3, 4, 5];
//! let approx = vec![1_i64, 2, 3, 9, 5];
//! assert!((recall_at_k(&exact, &approx, 5) - 0.8).abs() < 1e-9);
//! ```

use std::collections::HashSet;
use std::hash::Hash;

use sea_orm::sea_query::Value;
use sea_orm::{
    ConnectionTrait, DatabaseBackend, QueryResult, Statement, TransactionSession, TransactionTrait,
};

use crate::error::{ParadeDbError, ValidationError};
use crate::guc::{GucValue, ParadeDbGuc, PlannerWarningsLevel};
use crate::version::{PgSearchCapabilities, pg_search_capabilities};

/// Executes `SET LOCAL <guc> = <value>` on the current transaction/connection.
pub async fn set_local_guc<C: ConnectionTrait>(
    db: &C,
    guc: ParadeDbGuc,
    value: GucValue,
) -> Result<(), ParadeDbError> {
    let sql = guc.set_local_sql(&value)?;
    db.execute_unprepared(&sql).await?;
    Ok(())
}

/// Executes `SET <guc> = <value>` on the current session.
pub async fn set_guc<C: ConnectionTrait>(
    db: &C,
    guc: ParadeDbGuc,
    value: GucValue,
) -> Result<(), ParadeDbError> {
    let sql = guc.set_sql(&value)?;
    db.execute_unprepared(&sql).await?;
    Ok(())
}

/// Executes `RESET <guc>` on the current session.
pub async fn reset_guc<C: ConnectionTrait>(db: &C, guc: ParadeDbGuc) -> Result<(), ParadeDbError> {
    db.execute_unprepared(&guc.reset_sql()).await?;
    Ok(())
}

/// Executes `SHOW <guc>` and returns the raw text value.
pub async fn show_guc<C: ConnectionTrait>(
    db: &C,
    guc: ParadeDbGuc,
) -> Result<String, ParadeDbError> {
    let row = db
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            guc.show_sql(),
        ))
        .await?
        .ok_or_else(|| {
            ParadeDbError::Database(sea_orm::DbErr::Custom("SHOW returned no rows".into()))
        })?;
    Ok(row.try_get_by_index::<String>(0)?)
}

/// Sets `paradedb.planner_warnings = 'error'` on the current session so deprecated
/// V1 SQL and failed pushdown warnings fail immediately in tests.
pub async fn set_planner_warnings_error<C: ConnectionTrait>(db: &C) -> Result<(), ParadeDbError> {
    set_guc(
        db,
        ParadeDbGuc::PlannerWarnings,
        GucValue::PlannerWarnings(PlannerWarningsLevel::Error),
    )
    .await
}

/// Sets `paradedb.vector_cluster_max_probe` on the current session.
pub async fn set_vector_cluster_max_probe<C: ConnectionTrait>(
    db: &C,
    max_probe: i64,
) -> Result<(), ParadeDbError> {
    set_guc(
        db,
        ParadeDbGuc::VectorClusterMaxProbe,
        GucValue::Int(max_probe),
    )
    .await
}

/// Sets `paradedb.vector_adaptive_probing` on the current session.
pub async fn set_vector_adaptive_probing<C: ConnectionTrait>(
    db: &C,
    enabled: bool,
) -> Result<(), ParadeDbError> {
    set_guc(
        db,
        ParadeDbGuc::VectorAdaptiveProbing,
        GucValue::Bool(enabled),
    )
    .await
}

/// Sets `SET LOCAL paradedb.rank_join_min_rows = <rows>` (pass `0` for small test fixtures).
pub async fn set_local_rank_join_min_rows<C: ConnectionTrait>(
    db: &C,
    min_rows: i64,
) -> Result<(), ParadeDbError> {
    set_local_guc(db, ParadeDbGuc::RankJoinMinRows, GucValue::Int(min_rows)).await
}

/// Runs a vector search query with `SET LOCAL paradedb.enable_custom_scan = off`
/// inside a transaction so PostgreSQL computes exact brute-force nearest neighbors.
pub async fn vector_exact_search<C: TransactionTrait>(
    db: &C,
    sql: impl Into<String>,
    values: Vec<Value>,
) -> Result<Vec<QueryResult>, ParadeDbError> {
    let txn = db.begin().await?;
    set_local_guc(&txn, ParadeDbGuc::EnableCustomScan, GucValue::Bool(false)).await?;
    let stmt = Statement::from_sql_and_values(DatabaseBackend::Postgres, sql, values);
    let rows = txn.query_all_raw(stmt).await?;
    txn.commit().await?;
    Ok(rows)
}

/// Computes `Recall@k = |exact[..k] ∩ approx[..k]| / min(k, exact.len())`.
///
/// Returns `1.0` if `k == 0` or `exact` is empty.
#[must_use]
pub fn recall_at_k<T: Eq + Hash>(exact_ids: &[T], approx_ids: &[T], k: usize) -> f64 {
    let denom = k.min(exact_ids.len());
    if denom == 0 {
        return 1.0;
    }
    let exact_set: HashSet<&T> = exact_ids.iter().take(denom).collect();
    let hits = approx_ids
        .iter()
        .take(k)
        .filter(|id| exact_set.contains(id))
        .count();
    hits as f64 / denom as f64
}

/// Measures average `Recall@k` across a sample of `(sql, values)` vector queries by
/// comparing indexed ANN results against [`vector_exact_search`] for a given probe budget.
pub async fn measure_recall_at_k<C: TransactionTrait + ConnectionTrait>(
    db: &C,
    queries: &[(String, Vec<Value>)],
    id_column: &str,
    k: usize,
    cluster_max_probe: Option<i64>,
) -> Result<f64, ParadeDbError> {
    if queries.is_empty() || k == 0 {
        return Ok(1.0);
    }
    let mut total_recall = 0.0;
    for (sql, values) in queries {
        let exact_rows = vector_exact_search(db, sql.clone(), values.clone()).await?;
        let mut exact_ids = Vec::with_capacity(exact_rows.len());
        for row in &exact_rows {
            exact_ids.push(row.try_get::<i64>("", id_column)?);
        }

        let txn = db.begin().await?;
        if let Some(probe) = cluster_max_probe {
            set_local_guc(
                &txn,
                ParadeDbGuc::VectorClusterMaxProbe,
                GucValue::Int(probe),
            )
            .await?;
        }
        let approx_rows = txn
            .query_all_raw(Statement::from_sql_and_values(
                DatabaseBackend::Postgres,
                sql.clone(),
                values.clone(),
            ))
            .await?;
        txn.commit().await?;
        let mut approx_ids = Vec::with_capacity(approx_rows.len());
        for row in &approx_rows {
            approx_ids.push(row.try_get::<i64>("", id_column)?);
        }

        total_recall += recall_at_k(&exact_ids, &approx_ids, k);
    }
    Ok(total_recall / queries.len() as f64)
}

/// Queries `pg_extension` for the installed `pg_search` version and returns its
/// [`PgSearchCapabilities`] report (floor, target, and feature gates).
pub async fn pg_search_version_probe<C: ConnectionTrait>(
    db: &C,
) -> Result<PgSearchCapabilities, ParadeDbError> {
    let row = db
        .query_one_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            "SELECT extversion FROM pg_extension WHERE extname = 'pg_search'".to_string(),
        ))
        .await?
        .ok_or_else(|| {
            ParadeDbError::Database(sea_orm::DbErr::Custom(
                "pg_search extension is not installed".into(),
            ))
        })?;
    let ver: String = row.try_get("", "extversion")?;
    Ok(pg_search_capabilities(&ver))
}

/// Runtime capability probe for experimental pgvector types (`halfvec`, `sparsevec`, `bit`).
///
/// Executes `EXPLAIN` on `probe_sql`. If the server rejects the query or falls back to a
/// Postgres sort instead of ParadeDB ANN pushdown, returns
/// [`ValidationError::UnsupportedVectorType`] carrying the connected `pg_search` version.
pub async fn probe_vector_type_capability<C: ConnectionTrait>(
    db: &C,
    vector_type: &str,
    probe_sql: &str,
) -> Result<(), ParadeDbError> {
    let caps = pg_search_version_probe(db).await?;
    let explain_sql = format!("EXPLAIN {probe_sql}");
    match db
        .query_all_raw(Statement::from_string(
            DatabaseBackend::Postgres,
            explain_sql,
        ))
        .await
    {
        Ok(rows) => {
            let mut plan = String::new();
            for r in rows {
                if let Ok(line) = r.try_get_by_index::<String>(0) {
                    plan.push_str(&line);
                    plan.push('\n');
                }
            }
            if plan.contains("Custom Scan") && plan.contains("ParadeDB") {
                Ok(())
            } else {
                Err(ParadeDbError::Validation(
                    ValidationError::UnsupportedVectorType {
                        vector_type: vector_type.to_string(),
                        server_version: caps.version,
                    },
                ))
            }
        }
        Err(_) => Err(ParadeDbError::Validation(
            ValidationError::UnsupportedVectorType {
                vector_type: vector_type.to_string(),
                server_version: caps.version,
            },
        )),
    }
}

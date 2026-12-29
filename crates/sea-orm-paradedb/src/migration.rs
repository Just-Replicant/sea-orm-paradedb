//! SeaORM 2.0 migration helpers for ParadeDB indexes, extensions, and synonym tables.
//!
//! Concurrent operations (`CREATE INDEX CONCURRENTLY`, `DROP INDEX CONCURRENTLY`,
//! `REINDEX INDEX CONCURRENTLY`) cannot execute inside a PostgreSQL transaction.
//! SeaORM migrations run inside a transaction by default; override
//! `MigrationTrait::use_transaction(&self) -> Option<bool> { Some(false) }` for
//! concurrent migrations, or call the standalone non-transactional helpers on a
//! `&DatabaseConnection`.
//!
//! Vector indexes that partition by a scalar column set
//! `paradedb.vector_allow_scalar_partition` for the `CREATE INDEX` statement and
//! reset it afterwards, including when the statement fails. The helper pins one
//! pooled PostgreSQL connection so `SET`, `CREATE INDEX`, and `RESET` share a
//! session.
//!
//! ```no_run
//! use sea_orm_migration::SchemaManager;
//! use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
//! use sea_orm_paradedb::migration::{ParadeDbSchemaManagerExt, ensure_pg_search_ready};
//!
//! # async fn demo(manager: &SchemaManager<'_>) -> Result<(), sea_orm::DbErr> {
//! manager.create_pg_search_extension().await?;
//! ensure_pg_search_ready(manager.get_connection()).await?;
//! manager
//!     .create_paradedb_index(
//!         ParadeDbIndex::create("search_idx")
//!             .on("mock_items")
//!             .key("id")
//!             .field(ParadeDbField::col("description")),
//!     )
//!     .await?;
//! # Ok(())
//! # }
//! ```

use std::sync::Arc;

use async_trait::async_trait;
use sea_orm::sqlx::Executor;
use sea_orm::{
    ConnAcquireErr, ConnectionTrait, DatabaseConnection, DatabaseConnectionType, DatabaseExecutor,
    DbBackend, DbErr, RuntimeErr, Statement,
};
use sea_orm_migration::SchemaManager;
use sea_query_paradedb::ValidationError;
use sea_query_paradedb::indexing::{
    ParadeDbIndex, ParadeDbIndexAlterStatement, ParadeDbIndexCreateStatement,
    ParadeDbIndexDropStatement, ParadeDbReindexStatement, VECTOR_ALLOW_SCALAR_PARTITION_SQL,
    VECTOR_RESET_SCALAR_PARTITION_SQL,
};
use sea_query_paradedb::synonym::{
    SynonymIndexCreateStatement, SynonymTableCreateStatement, SynonymTableDropStatement,
};
use sea_query_paradedb::version::ensure_pg_search_version;

use crate::error::validation_to_db_err;

/// Validity flags for a ParadeDB index from `pg_index`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParadeDbIndexStatus {
    /// `pg_index.indisvalid`
    pub indisvalid: bool,
    /// `pg_index.indisready`
    pub indisready: bool,
    /// `pg_index.indislive`
    pub indislive: bool,
}

impl ParadeDbIndexStatus {
    /// Returns `true` when the index is valid, ready, and live.
    #[must_use]
    pub const fn is_ready(self) -> bool {
        self.indisvalid && self.indisready && self.indislive
    }
}

fn ensure_postgres(backend: DbBackend) -> Result<(), DbErr> {
    if backend != DbBackend::Postgres {
        return Err(DbErr::Custom(format!(
            "ParadeDB requires PostgreSQL (DbBackend::Postgres), got {backend:?}"
        )));
    }
    Ok(())
}

fn ensure_not_in_transaction(conn: &DatabaseExecutor<'_>) -> Result<(), DbErr> {
    match conn {
        DatabaseExecutor::Connection(_) => Ok(()),
        DatabaseExecutor::Transaction(_) | DatabaseExecutor::OwnedTransaction(_) => Err(
            validation_to_db_err(ValidationError::ConcurrentInTransaction),
        ),
    }
}

/// Reads `pg_extension.extversion` for `pg_search`.
pub async fn pg_search_extversion<C>(conn: &C) -> Result<String, DbErr>
where
    C: ConnectionTrait,
{
    ensure_postgres(conn.get_database_backend())?;
    let stmt = Statement::from_string(
        conn.get_database_backend(),
        "SELECT extversion FROM pg_extension WHERE extname = 'pg_search'".to_owned(),
    );
    conn.query_one_raw(stmt)
        .await?
        .ok_or_else(|| DbErr::Custom("pg_search extension is not installed".to_owned()))?
        .try_get_by_index::<String>(0)
}

/// Ensures `pg_search` is installed and meets [`sea_query_paradedb::MIN_PG_SEARCH_VERSION`].
pub async fn ensure_pg_search_ready<C>(conn: &C) -> Result<String, DbErr>
where
    C: ConnectionTrait,
{
    let version = pg_search_extversion(conn).await?;
    ensure_pg_search_version(&version).map_err(validation_to_db_err)?;
    Ok(version)
}

/// Reads `indisvalid`, `indisready`, and `indislive` for an index name.
pub async fn paradedb_index_status<C>(
    conn: &C,
    name: &str,
) -> Result<Option<ParadeDbIndexStatus>, DbErr>
where
    C: ConnectionTrait,
{
    ensure_postgres(conn.get_database_backend())?;
    let stmt = Statement::from_sql_and_values(
        conn.get_database_backend(),
        "SELECT i.indisvalid, i.indisready, i.indislive
         FROM pg_index i
         JOIN pg_class c ON c.oid = i.indexrelid
         WHERE c.relname = $1",
        [name.into()],
    );
    let Some(row) = conn.query_one_raw(stmt).await? else {
        return Ok(None);
    };
    Ok(Some(ParadeDbIndexStatus {
        indisvalid: row.try_get_by_index(0)?,
        indisready: row.try_get_by_index(1)?,
        indislive: row.try_get_by_index(2)?,
    }))
}

/// Drops leftover `INVALID` indexes whose names match `name`.
///
/// Use this after a cancelled `CREATE INDEX CONCURRENTLY` or `REINDEX CONCURRENTLY`.
pub async fn drop_invalid_paradedb_indexes<C>(conn: &C, name: &str) -> Result<u64, DbErr>
where
    C: ConnectionTrait,
{
    ensure_postgres(conn.get_database_backend())?;
    let stmt = Statement::from_sql_and_values(
        conn.get_database_backend(),
        "SELECT n.nspname, c.relname
         FROM pg_index i
         JOIN pg_class c ON c.oid = i.indexrelid
         JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE c.relname = $1 AND NOT i.indisvalid",
        [name.into()],
    );
    let rows = conn.query_all_raw(stmt).await?;
    let mut dropped = 0;
    for row in rows {
        let schema: String = row.try_get_by_index(0)?;
        let relname: String = row.try_get_by_index(1)?;
        let sql = ParadeDbIndex::drop(relname)
            .schema(schema)
            .if_exists()
            .build_sql()
            .map_err(validation_to_db_err)?;
        conn.execute_unprepared(&sql).await?;
        dropped += 1;
    }
    Ok(dropped)
}

/// Extension trait adding ParadeDB DDL operations to SeaORM's [`SchemaManager`].
#[async_trait]
pub trait ParadeDbSchemaManagerExt {
    /// Executes `CREATE EXTENSION IF NOT EXISTS pg_search`.
    async fn create_pg_search_extension(&self) -> Result<(), DbErr>;

    /// Executes a ParadeDB `CREATE INDEX ... USING paradedb` statement.
    ///
    /// If `stmt.is_concurrent()` is true, this method enforces that the manager's
    /// connection is not inside a transaction.
    async fn create_paradedb_index(&self, stmt: ParadeDbIndexCreateStatement) -> Result<(), DbErr>;

    /// Executes `CREATE INDEX CONCURRENTLY ... USING paradedb` outside a transaction.
    ///
    /// Refuses to run when the `SchemaManager` is backed by a transaction; set
    /// `fn use_transaction(&self) -> Option<bool> { Some(false) }` on the migration.
    async fn create_paradedb_index_concurrently(
        &self,
        stmt: ParadeDbIndexCreateStatement,
    ) -> Result<(), DbErr>;

    /// Executes `DROP INDEX [IF EXISTS] "name"`.
    async fn drop_paradedb_index(&self, name: &str, if_exists: bool) -> Result<(), DbErr>;

    /// Executes `DROP INDEX CONCURRENTLY [IF EXISTS] "name"` outside a transaction.
    async fn drop_paradedb_index_concurrently(
        &self,
        name: &str,
        if_exists: bool,
    ) -> Result<(), DbErr>;

    /// Executes a custom [`ParadeDbIndexDropStatement`].
    async fn drop_paradedb_index_stmt(&self, stmt: ParadeDbIndexDropStatement)
    -> Result<(), DbErr>;

    /// Executes `ALTER INDEX ... SET (...) | RESET (...)`.
    async fn alter_paradedb_index(&self, stmt: ParadeDbIndexAlterStatement) -> Result<(), DbErr>;

    /// Executes `REINDEX INDEX "name"`.
    async fn reindex_paradedb_index(&self, name: &str) -> Result<(), DbErr>;

    /// Executes `REINDEX INDEX CONCURRENTLY "name"` outside a transaction.
    async fn reindex_paradedb_index_concurrently(&self, name: &str) -> Result<(), DbErr>;

    /// Executes a [`ParadeDbReindexStatement`].
    async fn reindex_paradedb_index_stmt(
        &self,
        stmt: ParadeDbReindexStatement,
    ) -> Result<(), DbErr>;

    /// Creates a ParadeDB synonym table (`pdb.synonym_rule`).
    async fn create_synonym_table(&self, stmt: SynonymTableCreateStatement) -> Result<(), DbErr>;

    /// Drops a ParadeDB synonym table.
    async fn drop_synonym_table(&self, stmt: SynonymTableDropStatement) -> Result<(), DbErr>;

    /// Creates a ParadeDB synonym index on a `pdb.synonym_rule` column.
    async fn create_synonym_index(&self, stmt: SynonymIndexCreateStatement) -> Result<(), DbErr>;

    /// Creates a ParadeDB synonym index concurrently outside a transaction.
    async fn create_synonym_index_concurrently(
        &self,
        stmt: SynonymIndexCreateStatement,
    ) -> Result<(), DbErr>;
}

#[async_trait]
impl ParadeDbSchemaManagerExt for SchemaManager<'_> {
    async fn create_pg_search_extension(&self) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        let sql = ParadeDbIndex::create_extension().build_sql();
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn create_paradedb_index(&self, stmt: ParadeDbIndexCreateStatement) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        if stmt.is_concurrent() {
            ensure_not_in_transaction(self.get_connection())?;
        }
        execute_create_index_on_executor(self.get_connection(), &stmt).await
    }

    async fn create_paradedb_index_concurrently(
        &self,
        stmt: ParadeDbIndexCreateStatement,
    ) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        ensure_not_in_transaction(self.get_connection())?;
        execute_create_index_on_executor(self.get_connection(), &stmt.concurrently()).await
    }

    async fn drop_paradedb_index(&self, name: &str, if_exists: bool) -> Result<(), DbErr> {
        let mut stmt = ParadeDbIndex::drop(name);
        if if_exists {
            stmt = stmt.if_exists();
        }
        self.drop_paradedb_index_stmt(stmt).await
    }

    async fn drop_paradedb_index_concurrently(
        &self,
        name: &str,
        if_exists: bool,
    ) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        ensure_not_in_transaction(self.get_connection())?;
        let mut stmt = ParadeDbIndex::drop(name).concurrently();
        if if_exists {
            stmt = stmt.if_exists();
        }
        let sql = stmt.build_sql().map_err(validation_to_db_err)?;
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn drop_paradedb_index_stmt(
        &self,
        stmt: ParadeDbIndexDropStatement,
    ) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        if stmt.is_concurrent() {
            ensure_not_in_transaction(self.get_connection())?;
        }
        let sql = stmt.build_sql().map_err(validation_to_db_err)?;
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn alter_paradedb_index(&self, stmt: ParadeDbIndexAlterStatement) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        let sql = stmt.build_sql().map_err(validation_to_db_err)?;
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn reindex_paradedb_index(&self, name: &str) -> Result<(), DbErr> {
        self.reindex_paradedb_index_stmt(ParadeDbIndex::reindex(name))
            .await
    }

    async fn reindex_paradedb_index_concurrently(&self, name: &str) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        ensure_not_in_transaction(self.get_connection())?;
        let sql = ParadeDbIndex::reindex(name)
            .concurrently()
            .build_sql()
            .map_err(validation_to_db_err)?;
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn reindex_paradedb_index_stmt(
        &self,
        stmt: ParadeDbReindexStatement,
    ) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        if stmt.is_concurrent() {
            ensure_not_in_transaction(self.get_connection())?;
        }
        let sql = stmt.build_sql().map_err(validation_to_db_err)?;
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn create_synonym_table(&self, stmt: SynonymTableCreateStatement) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        let sql = stmt.build_sql().map_err(validation_to_db_err)?;
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn drop_synonym_table(&self, stmt: SynonymTableDropStatement) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        let sql = stmt.build_sql();
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn create_synonym_index(&self, stmt: SynonymIndexCreateStatement) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        if stmt.is_concurrent() {
            ensure_not_in_transaction(self.get_connection())?;
        }
        let sql = stmt.build_sql().map_err(validation_to_db_err)?;
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }

    async fn create_synonym_index_concurrently(
        &self,
        stmt: SynonymIndexCreateStatement,
    ) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        ensure_not_in_transaction(self.get_connection())?;
        let sql = stmt
            .concurrently()
            .build_sql()
            .map_err(validation_to_db_err)?;
        self.get_connection().execute_unprepared(&sql).await?;
        Ok(())
    }
}

/// Non-transactional operator helper for building a ParadeDB index concurrently
/// directly on a [`DatabaseConnection`] outside the migrator.
pub async fn create_index_concurrently(
    conn: &DatabaseConnection,
    stmt: ParadeDbIndexCreateStatement,
) -> Result<(), DbErr> {
    ensure_postgres(conn.get_database_backend())?;
    execute_create_index_on_connection(conn, &stmt.concurrently()).await
}

async fn execute_create_index_on_executor(
    conn: &DatabaseExecutor<'_>,
    stmt: &ParadeDbIndexCreateStatement,
) -> Result<(), DbErr> {
    match conn {
        DatabaseExecutor::Connection(db) => execute_create_index_on_connection(db, stmt).await,
        DatabaseExecutor::Transaction(_) | DatabaseExecutor::OwnedTransaction(_) => {
            execute_create_index_on_session(conn, stmt).await
        }
    }
}

async fn execute_create_index_on_connection(
    conn: &DatabaseConnection,
    stmt: &ParadeDbIndexCreateStatement,
) -> Result<(), DbErr> {
    if stmt.requires_vector_scalar_partition_guc()
        && matches!(
            conn.inner,
            DatabaseConnectionType::SqlxPostgresPoolConnection(_)
        )
    {
        return execute_create_index_on_pinned_pool(conn, stmt).await;
    }
    execute_create_index_on_session(conn, stmt).await
}

async fn execute_create_index_on_session<C>(
    conn: &C,
    stmt: &ParadeDbIndexCreateStatement,
) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    let needs_guc = stmt.requires_vector_scalar_partition_guc();
    if needs_guc {
        conn.execute_unprepared(VECTOR_ALLOW_SCALAR_PARTITION_SQL)
            .await?;
    }
    let create_result = async {
        let sql = stmt.build_sql().map_err(validation_to_db_err)?;
        conn.execute_unprepared(&sql).await?;
        Ok(())
    }
    .await;
    if needs_guc {
        let reset_result = conn
            .execute_unprepared(VECTOR_RESET_SCALAR_PARTITION_SQL)
            .await;
        create_result?;
        reset_result?;
        return Ok(());
    }
    create_result
}

async fn execute_create_index_on_pinned_pool(
    conn: &DatabaseConnection,
    stmt: &ParadeDbIndexCreateStatement,
) -> Result<(), DbErr> {
    let sql = stmt.build_sql().map_err(validation_to_db_err)?;
    let pool = conn.get_postgres_connection_pool();
    let mut pinned = pool.acquire().await.map_err(sqlx_acquire_err)?;

    execute_sqlx(&mut pinned, VECTOR_ALLOW_SCALAR_PARTITION_SQL).await?;
    let create_result = execute_sqlx(&mut pinned, &sql).await;
    let reset_result = execute_sqlx(&mut pinned, VECTOR_RESET_SCALAR_PARTITION_SQL).await;
    create_result?;
    reset_result
}

async fn execute_sqlx(
    conn: &mut sea_orm::sqlx::pool::PoolConnection<sea_orm::sqlx::Postgres>,
    sql: &str,
) -> Result<(), DbErr> {
    conn.execute(sea_orm::sqlx::AssertSqlSafe(sql.to_owned()))
        .await
        .map_err(sqlx_exec_err)?;
    Ok(())
}

fn sqlx_exec_err(err: sea_orm::sqlx::Error) -> DbErr {
    DbErr::Exec(RuntimeErr::SqlxError(Arc::new(err)))
}

fn sqlx_acquire_err(err: sea_orm::sqlx::Error) -> DbErr {
    match err {
        sea_orm::sqlx::Error::PoolTimedOut => DbErr::ConnectionAcquire(ConnAcquireErr::Timeout),
        sea_orm::sqlx::Error::PoolClosed => {
            DbErr::ConnectionAcquire(ConnAcquireErr::ConnectionClosed)
        }
        other => DbErr::Conn(RuntimeErr::SqlxError(Arc::new(other))),
    }
}

/// Non-transactional operator helper for dropping a ParadeDB index concurrently
/// directly on a [`DatabaseConnection`] outside the migrator.
pub async fn drop_index_concurrently(
    conn: &DatabaseConnection,
    name: &str,
    if_exists: bool,
) -> Result<(), DbErr> {
    ensure_postgres(conn.get_database_backend())?;
    let mut stmt = ParadeDbIndex::drop(name).concurrently();
    if if_exists {
        stmt = stmt.if_exists();
    }
    let sql = stmt.build_sql().map_err(validation_to_db_err)?;
    conn.execute_unprepared(&sql).await?;
    Ok(())
}

/// Non-transactional operator helper for reindexing a ParadeDB index concurrently
/// directly on a [`DatabaseConnection`] outside the migrator.
pub async fn reindex_concurrently(conn: &DatabaseConnection, name: &str) -> Result<(), DbErr> {
    ensure_postgres(conn.get_database_backend())?;
    let sql = ParadeDbIndex::reindex(name)
        .concurrently()
        .build_sql()
        .map_err(validation_to_db_err)?;
    conn.execute_unprepared(&sql).await?;
    Ok(())
}

/// Progress snapshot from PostgreSQL's `pg_stat_progress_create_index` view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexBuildProgress {
    /// Backend process ID running the index build.
    pub pid: i32,
    /// Target table name.
    pub table_name: String,
    /// Target index name.
    pub index_name: String,
    /// SQL command (`CREATE INDEX CONCURRENTLY`, `REINDEX CONCURRENTLY`, etc.).
    pub command: String,
    /// Current build phase.
    pub phase: String,
    /// Total blocks to scan.
    pub blocks_total: i64,
    /// Blocks scanned so far.
    pub blocks_done: i64,
    /// Total tuples to index.
    pub tuples_total: i64,
    /// Tuples indexed so far.
    pub tuples_done: i64,
}

/// Polls `pg_stat_progress_create_index` from a second connection during a concurrent build.
pub async fn poll_index_build_progress(
    conn: &DatabaseConnection,
    index_name: Option<&str>,
) -> Result<Vec<IndexBuildProgress>, DbErr> {
    ensure_postgres(conn.get_database_backend())?;
    let sql = sea_query_paradedb::diagnostics::index_progress_sql(index_name)
        .map_err(validation_to_db_err)?;
    let rows = conn
        .query_all_raw(Statement::from_string(
            sea_orm::DatabaseBackend::Postgres,
            sql,
        ))
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(IndexBuildProgress {
            pid: row.try_get("", "pid")?,
            table_name: row.try_get("", "table_name")?,
            index_name: row.try_get("", "index_name")?,
            command: row.try_get("", "command")?,
            phase: row.try_get("", "phase")?,
            blocks_total: row.try_get("", "blocks_total")?,
            blocks_done: row.try_get("", "blocks_done")?,
            tuples_total: row.try_get("", "tuples_total")?,
            tuples_done: row.try_get("", "tuples_done")?,
        });
    }
    Ok(out)
}

/// Zero-downtime ParadeDB index rebuild orchestrator:
///
/// 1. Creates the replacement index (`*_v2`) concurrently.
/// 2. Verifies `indisvalid && indisready && indislive` via [`paradedb_index_status`].
/// 3. Drops the old index concurrently.
/// 4. On any error or invalid index state, cleans up leftover `INVALID` indexes on the table.
pub async fn rebuild_index_zero_downtime(
    conn: &DatabaseConnection,
    table_name: &str,
    old_index_name: &str,
    new_index_name: &str,
    new_stmt: &ParadeDbIndexCreateStatement,
) -> Result<ParadeDbIndexStatus, DbErr> {
    ensure_postgres(conn.get_database_backend())?;
    if let Err(err) = create_index_concurrently(conn, new_stmt.clone()).await {
        let _ = drop_invalid_paradedb_indexes(conn, table_name).await;
        return Err(err);
    }
    let status = paradedb_index_status(conn, new_index_name)
        .await?
        .ok_or_else(|| {
            DbErr::Custom(format!(
                "rebuilt index {new_index_name:?} not found in pg_index"
            ))
        })?;
    if !(status.indisvalid && status.indisready && status.indislive) {
        let _ = drop_invalid_paradedb_indexes(conn, table_name).await;
        return Err(DbErr::Custom(format!(
            "rebuilt index {new_index_name:?} is not healthy (valid={}, ready={}, live={})",
            status.indisvalid, status.indisready, status.indislive
        )));
    }
    drop_index_concurrently(conn, old_index_name, true).await?;
    Ok(status)
}

/// Executes `ALTER EXTENSION pg_search UPDATE [TO '<version>']`.
pub async fn alter_extension_update(
    conn: &DatabaseConnection,
    target_version: Option<&str>,
) -> Result<(), DbErr> {
    ensure_postgres(conn.get_database_backend())?;
    let sql = crate::indexing::alter_extension_update_sql(target_version)
        .map_err(validation_to_db_err)?;
    conn.execute_unprepared(&sql).await?;
    Ok(())
}

/// Converts an existing pgvector `vector(N)` column to ParadeDB native `pdb.vector(N)`
/// by dropping the old index, altering the column type, and recreating the ParadeDB index.
pub async fn convert_pgvector_to_pdb_vector(
    conn: &DatabaseConnection,
    table: &str,
    column: &str,
    old_index_name: &str,
    dimensions: u32,
    recreate_index: &ParadeDbIndexCreateStatement,
) -> Result<(), DbErr> {
    ensure_postgres(conn.get_database_backend())?;
    let stmts = crate::indexing::pgvector_to_pdb_vector_migration_sql(
        table,
        column,
        old_index_name,
        dimensions,
        recreate_index,
    )
    .map_err(validation_to_db_err)?;
    for sql in stmts {
        conn.execute_unprepared(&sql).await?;
    }
    Ok(())
}

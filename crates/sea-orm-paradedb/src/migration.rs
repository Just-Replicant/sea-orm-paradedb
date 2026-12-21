//! SeaORM 2.0 migration helpers for ParadeDB indexes, extensions, and synonym tables.
//!
//! Concurrent operations (`CREATE INDEX CONCURRENTLY`, `DROP INDEX CONCURRENTLY`,
//! `REINDEX INDEX CONCURRENTLY`) cannot execute inside a PostgreSQL transaction.
//! SeaORM migrations run inside a transaction by default; override
//! `MigrationTrait::use_transaction(&self) -> Option<bool> { Some(false) }` for
//! concurrent migrations, or call the standalone non-transactional helpers on a
//! `&DatabaseConnection`.

use async_trait::async_trait;
use sea_orm::{ConnectionTrait, DatabaseConnection, DatabaseExecutor, DbBackend, DbErr};
use sea_orm_migration::SchemaManager;
use sea_query_paradedb::ValidationError;
use sea_query_paradedb::indexing::{
    ParadeDbIndex, ParadeDbIndexAlterStatement, ParadeDbIndexCreateStatement,
    ParadeDbIndexDropStatement, ParadeDbReindexStatement, VECTOR_ALLOW_SCALAR_PARTITION_SQL,
};
use sea_query_paradedb::synonym::{SynonymIndexCreateStatement, SynonymTableCreateStatement};

use crate::error::validation_to_db_err;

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
        execute_create_index(self.get_connection(), &stmt).await
    }

    async fn create_paradedb_index_concurrently(
        &self,
        stmt: ParadeDbIndexCreateStatement,
    ) -> Result<(), DbErr> {
        ensure_postgres(self.get_database_backend())?;
        ensure_not_in_transaction(self.get_connection())?;
        execute_create_index(self.get_connection(), &stmt.concurrently()).await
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
    execute_create_index(conn, &stmt.concurrently()).await
}

async fn execute_create_index<C>(conn: &C, stmt: &ParadeDbIndexCreateStatement) -> Result<(), DbErr>
where
    C: ConnectionTrait,
{
    if stmt.requires_vector_scalar_partition_guc() {
        conn.execute_unprepared(VECTOR_ALLOW_SCALAR_PARTITION_SQL)
            .await?;
    }
    let sql = stmt.build_sql().map_err(validation_to_db_err)?;
    conn.execute_unprepared(&sql).await?;
    Ok(())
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

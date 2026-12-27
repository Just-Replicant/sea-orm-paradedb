//! Hybrid Reciprocal Rank Fusion (RRF) query builder and SeaORM async execution helper.
//!
//! Re-exports [`sea_query_paradedb::hybrid`] and adds [`execute_rrf`] for running an
//! [`RrfBuilder`] against any SeaORM [`ConnectionTrait`].

use sea_orm::{ConnectionTrait, DbBackend, FromQueryResult, Statement};

use crate::error::ParadeDbError;

pub use sea_query_paradedb::hybrid::{DEFAULT_RRF_K, RrfBranch, RrfBranchKind, RrfBuilder, rrf};

/// Executes an [`RrfBuilder`] hybrid search query on PostgreSQL and decodes rows into `M`.
pub async fn execute_rrf<C, M>(db: &C, builder: RrfBuilder) -> Result<Vec<M>, ParadeDbError>
where
    C: ConnectionTrait,
    M: FromQueryResult + Send,
{
    let (sql, values) = builder.build_sql()?;
    let stmt = Statement::from_sql_and_values(DbBackend::Postgres, sql, values);
    M::find_by_statement(stmt)
        .all(db)
        .await
        .map_err(ParadeDbError::from)
}

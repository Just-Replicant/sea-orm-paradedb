//! Hybrid Reciprocal Rank Fusion (RRF) and linear score fusion builders and SeaORM async execution helpers.
//!
//! Re-exports [`sea_query_paradedb::hybrid`] and adds [`execute_rrf`] and [`execute_linear`]
//! for running hybrid search queries against any SeaORM [`ConnectionTrait`].

use sea_orm::{ConnectionTrait, DbBackend, FromQueryResult, Statement};

use crate::error::ParadeDbError;

pub use sea_query_paradedb::hybrid::{
    DEFAULT_RRF_K, LinearFusionBuilder, Normalization, RrfBranch, RrfBranchKind, RrfBuilder,
    linear, rrf,
};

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

/// Executes a [`LinearFusionBuilder`] hybrid search query on PostgreSQL and decodes rows into `M`.
pub async fn execute_linear<C, M>(
    db: &C,
    builder: LinearFusionBuilder,
) -> Result<Vec<M>, ParadeDbError>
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

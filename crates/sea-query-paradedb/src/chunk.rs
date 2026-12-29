//! Chunked vector search (`distinct_by`) helpers for multi-embedding documents.
//!
//! Emits ParadeDB's canonical `GROUP BY document_id` + `MIN(distance)` Top-K shape:
//! `SELECT document_id, MIN(embedding <op> $1) AS distance FROM <table> WHERE document_id IS NOT NULL`
//! `GROUP BY document_id ORDER BY distance ASC NULLS LAST, document_id ASC LIMIT <k>`.
//!
//! Live `EXPLAIN` requires `ParadeDB Aggregate Scan` with `distinct_by=<document_id>`.
//! Both `document_id` and `embedding` must be included in the ParadeDB index.
//!
//! ```
//! use sea_query::PostgresQueryBuilder;
//! use sea_query_paradedb::chunk::nearest_documents;
//! use sea_query_paradedb::indexing::VectorMetric;
//!
//! let stmt = nearest_documents("document_chunks", "document_id", "embedding", VectorMetric::Cosine, vec![1.0_f32, 0.0, 0.0], 5).unwrap();
//! let (sql, _) = stmt.build(PostgresQueryBuilder);
//! assert!(sql.contains("GROUP BY"));
//! assert!(sql.contains("IS NOT NULL"));
//! assert!(sql.contains("NULLS LAST"));
//! ```

use sea_query::{
    Alias, Expr, ExprTrait, IntoColumnRef, IntoTableRef, NullOrdering, Order, Query,
    SelectStatement,
};

use crate::error::ValidationError;
use crate::indexing::VectorMetric;
use crate::vector::{IntoPdbVector, VectorRhs, distance_expr};

/// Builder for chunked vector search returning one row per `document_id`
/// ranked by its nearest chunk.
#[derive(Debug, Clone)]
pub struct ChunkSearchBuilder {
    table: sea_query::TableRef,
    document_id_col: sea_query::ColumnRef,
    embedding_col: sea_query::ColumnRef,
    metric: VectorMetric,
    rhs: VectorRhs,
    limit: u64,
    distance_alias: String,
    filters: Vec<Expr>,
}

impl ChunkSearchBuilder {
    /// Creates a new chunked vector search builder.
    pub fn new(
        table: impl IntoTableRef,
        document_id_col: impl IntoColumnRef,
        embedding_col: impl IntoColumnRef,
        metric: VectorMetric,
        query_vec: impl IntoPdbVector,
        limit: u64,
    ) -> Self {
        Self {
            table: table.into_table_ref(),
            document_id_col: document_id_col.into_column_ref(),
            embedding_col: embedding_col.into_column_ref(),
            metric,
            rhs: query_vec.into_pdb_vector(),
            limit,
            distance_alias: "distance".to_string(),
            filters: Vec::new(),
        }
    }

    /// Sets the SQL alias for the `MIN(distance)` projection (default: `distance`).
    #[must_use]
    pub fn distance_alias(mut self, alias: impl Into<String>) -> Self {
        self.distance_alias = alias.into();
        self
    }

    /// Appends an eligibility `WHERE` filter (ANDed with `document_id IS NOT NULL`).
    #[must_use]
    pub fn and_where(mut self, predicate: Expr) -> Self {
        self.filters.push(predicate);
        self
    }

    /// Builds the SeaQuery [`SelectStatement`].
    pub fn build(self) -> Result<SelectStatement, ValidationError> {
        if self.limit == 0 {
            return Err(ValidationError::InvalidChunkSearchConfig(
                "chunked vector search requires limit >= 1".to_string(),
            ));
        }
        if self.distance_alias.trim().is_empty() {
            return Err(ValidationError::InvalidChunkSearchConfig(
                "distance alias cannot be empty".to_string(),
            ));
        }

        let dist = distance_expr(Expr::col(self.embedding_col.clone()), self.metric, self.rhs)?;
        let min_dist = Expr::cust_with_exprs("MIN($1)", [dist]);
        let dist_alias = Alias::new(&self.distance_alias);

        let mut stmt = Query::select();
        stmt.column(self.document_id_col.clone())
            .expr_as(min_dist, dist_alias.clone())
            .from(self.table)
            .and_where(Expr::col(self.document_id_col.clone()).is_not_null());

        for filter in self.filters {
            stmt.and_where(filter);
        }

        stmt.group_by_col(self.document_id_col.clone())
            .order_by_expr_with_nulls(Expr::col(dist_alias), Order::Asc, NullOrdering::Last)
            .order_by(self.document_id_col, Order::Asc)
            .limit(self.limit);

        Ok(stmt)
    }
}

/// Convenience constructor returning the built chunked vector search [`SelectStatement`].
pub fn nearest_documents(
    table: impl IntoTableRef,
    document_id_col: impl IntoColumnRef,
    embedding_col: impl IntoColumnRef,
    metric: VectorMetric,
    query_vec: impl IntoPdbVector,
    limit: u64,
) -> Result<SelectStatement, ValidationError> {
    ChunkSearchBuilder::new(
        table,
        document_id_col,
        embedding_col,
        metric,
        query_vec,
        limit,
    )
    .build()
}

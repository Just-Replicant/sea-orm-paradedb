//! Demonstrates ParadeDB chunked vector search (`distinct_by`) with `nearest_documents`.

use sea_orm_paradedb::chunk::nearest_documents;
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex, VectorField, VectorMetric};
use sea_query::PostgresQueryBuilder;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let index_sql = ParadeDbIndex::create("document_chunks_search_idx")
        .on("document_chunks")
        .key("id")
        .field(ParadeDbField::col("document_id"))
        .vector(VectorField::col("embedding", VectorMetric::Cosine))
        .build_sql()?;
    println!("-- Chunk table index DDL\n{index_sql};\n");

    let stmt = nearest_documents(
        "document_chunks",
        "document_id",
        "embedding",
        VectorMetric::Cosine,
        vec![1.0_f32, 0.0, 0.0],
        5,
    )?;
    let (sql, values) = stmt.build(PostgresQueryBuilder);
    println!("-- Chunked nearest-documents SQL\n{sql};\n-- Params: {values:?}");
    Ok(())
}

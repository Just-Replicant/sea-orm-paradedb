//! Demonstrates Citus + ParadeDB distributed table and index DDL.
//! Prints the ordered SQL statements when Citus is not installed.

use sea_orm_paradedb::citus;
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let index_sql = ParadeDbIndex::create("articles_search_idx")
        .on("articles")
        .key("id")
        .field(ParadeDbField::col("title"))
        .field(ParadeDbField::col("body"))
        .build_sql()?;

    let stmts = citus::create_paradedb_index_after_distribute("articles", "author_id", index_sql)?;
    println!(
        "-- shared_preload_libraries = '{}'",
        citus::CITUS_SHARED_PRELOAD_LIBRARIES
    );
    for stmt in stmts {
        println!("{stmt};");
    }
    Ok(())
}

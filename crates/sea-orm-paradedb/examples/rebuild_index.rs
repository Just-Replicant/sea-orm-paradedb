//! Demonstrates zero-downtime ParadeDB index rebuild SQL and progress polling queries.

use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_orm_paradedb::tokenizer::{LiteralOptions, SimpleOptions, Tokenizer};
use sea_query_paradedb::diagnostics;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let new_index = ParadeDbIndex::create("mock_items_search_idx_v2")
        .on("mock_items")
        .concurrently()
        .if_not_exists()
        .key("id")
        .field(
            ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .field(
            ParadeDbField::col("category")
                .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
        );

    println!(
        "-- Step 1: Create v2 index concurrently (outside transaction)\n{};\n",
        new_index.build_sql()?
    );
    println!(
        "-- Step 2: Poll progress from a second connection\n{};\n",
        diagnostics::index_progress_sql(Some("mock_items_search_idx_v2"))?
    );
    println!(
        "-- Step 3: Drop old index concurrently once v2 is valid/ready/live\n{};",
        ParadeDbIndex::drop("mock_items_search_idx")
            .concurrently()
            .if_exists()
            .build_sql()?
    );
    Ok(())
}

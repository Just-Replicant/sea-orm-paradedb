//! Build a ParadeDB `CREATE INDEX` statement without a database connection.

use sea_query_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_query_paradedb::tokenizer::{LiteralOptions, SimpleOptions, Tokenizer};

fn main() -> Result<(), sea_query_paradedb::ValidationError> {
    let sql = ParadeDbIndex::create("search_idx")
        .on("items")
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
        )
        .partition_by(["tenant_id"])
        .build_sql()?;
    println!("{sql}");
    Ok(())
}

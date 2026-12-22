//! Build ParadeDB index SQL through the SeaORM facade.

use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex, VectorField, VectorMetric};
use sea_orm_paradedb::tokenizer::{SimpleOptions, Tokenizer};

fn main() -> Result<(), sea_orm_paradedb::ValidationError> {
    let sql = ParadeDbIndex::create("items_search_idx")
        .on("items")
        .key("id")
        .field(
            ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .vector(VectorField::col("embedding", VectorMetric::Cosine))
        .unpartitioned()
        .build_sql()?;
    println!("{sql}");
    Ok(())
}

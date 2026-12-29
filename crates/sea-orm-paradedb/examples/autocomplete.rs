//! Demonstrates ParadeDB autocomplete using an `edge_ngram` alias + `pdb.phrase_prefix`.

use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_orm_paradedb::search::{self, AutocompleteOptions, ScoreVisibility};
use sea_orm_paradedb::tokenizer::{EdgeNgramOptions, Tokenizer};
use sea_query::{Alias, Order, PostgresQueryBuilder, Query};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let index_sql = ParadeDbIndex::create("products_autocomplete_idx")
        .on("products")
        .key("id")
        .field(
            ParadeDbField::col("title").with_tokenizer(Tokenizer::edge_ngram_with(
                2,
                12,
                EdgeNgramOptions::default().alias("title_ngram"),
            )),
        )
        .build_sql()?;
    println!("-- Autocomplete index DDL\n{index_sql};\n");

    let pred = search::autocomplete(
        Alias::new("title"),
        "runn",
        AutocompleteOptions::default()
            .edge_ngram_alias("title_ngram")
            .max_expansion(50)
            .prefix_boost(1.5),
    )?;
    let score = search::score_with_visibility("id", ScoreVisibility::PrivateIndex)?;
    let (sql, values) = Query::select()
        .column(Alias::new("id"))
        .column(Alias::new("title"))
        .expr_as(score.clone(), Alias::new("score"))
        .from(Alias::new("products"))
        .and_where(pred)
        .order_by_expr(score, Order::Desc)
        .order_by(Alias::new("id"), Order::Asc)
        .limit(10)
        .build(PostgresQueryBuilder);
    println!("-- Autocomplete SQL\n{sql};\n-- Params: {values:?}");
    Ok(())
}

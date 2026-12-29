//! Runnable SeaORM 1.1 / SeaQuery 0.32 ParadeDB search and index DDL example.

use sea_orm_1_paradedb::indexing::{ParadeDbIndex, VectorMetric};
use sea_orm_1_paradedb::json::{JsonDynamicRules, JsonDynamicType};
use sea_orm_1_paradedb::prelude::*;
use sea_orm_1_paradedb::tokenizer::{SimpleOptions, Tokenizer};
use sea_query::{Alias, Expr, Order, PostgresQueryBuilder, Query};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let idx_sql = ParadeDbIndex::create("mock_items_search_idx")
        .on("mock_items")
        .key("id")
        .tokenized_col(
            "description",
            &Tokenizer::simple(SimpleOptions::default().stemmer("english")),
        )?
        .json_dynamic_col(
            "metadata",
            &JsonDynamicRules::new().match_key("*_count", JsonDynamicType::I64),
        )?
        .vector_col("embedding", VectorMetric::Cosine)
        .build_sql()?;
    println!("-- SeaORM 1.1 ParadeDB Index DDL\n{idx_sql};\n");

    let score = search::score_with_visibility("id", ScoreVisibility::PrivateIndex)?;
    let snippet = search::snippet("description", Some("<mark>"), Some("</mark>"), Some(120));
    let (sql, values) = Query::select()
        .column(Alias::new("id"))
        .expr_as(score.clone(), Alias::new("score"))
        .expr_as(snippet, Alias::new("snippet"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
        .order_by_expr(score, Order::Desc)
        .order_by(Alias::new("id"), Order::Asc)
        .limit(10)
        .build(PostgresQueryBuilder);
    println!("-- SeaORM 1.1 Search SQL\n{sql};\n-- Params: {values:?}");
    Ok(())
}

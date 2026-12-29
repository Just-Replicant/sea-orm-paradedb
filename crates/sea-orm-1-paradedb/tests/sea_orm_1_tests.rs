use sea_orm_1_paradedb::indexing::{ParadeDbIndex, VectorMetric};
use sea_orm_1_paradedb::json::{JsonDynamicRules, JsonDynamicType};
use sea_orm_1_paradedb::prelude::*;
use sea_orm_1_paradedb::tokenizer::{SimpleOptions, Tokenizer};
use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};

#[test]
fn sea_orm_1_operators_and_score_visibility() {
    assert!(search::score_with_visibility("id", ScoreVisibility::Omit).is_err());
    let score = search::score_with_visibility("id", ScoreVisibility::PrivateIndex).unwrap();
    let (sql, _) = Query::select()
        .column(Alias::new("id"))
        .expr_as(score, Alias::new("score"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
        .and_where(Expr::col(Alias::new("category")).pdb_term("footwear"))
        .limit(10)
        .build(PostgresQueryBuilder);
    assert!(sql.contains("|||"));
    assert!(sql.contains("==="));
    assert!(sql.contains("pdb.score"));
}

#[test]
fn sea_orm_1_index_ddl_and_json_dynamic() {
    let rules = JsonDynamicRules::new().match_key("*_count", JsonDynamicType::I64);
    let sql = ParadeDbIndex::create("search_idx")
        .on("mock_items")
        .key("id")
        .tokenized_col(
            "description",
            &Tokenizer::simple(SimpleOptions::default().stemmer("english")),
        )
        .unwrap()
        .json_dynamic_col("metadata", &rules)
        .unwrap()
        .vector_col("embedding", VectorMetric::Cosine)
        .build_sql()
        .unwrap();
    assert!(sql.contains("USING paradedb"));
    assert!(sql.contains("pdb.json_dynamic"));
    assert!(sql.contains("pdb.vector_cosine_ops"));
}

#[test]
fn sea_orm_1_facets_and_hybrid_rrf() {
    use sea_orm_1_paradedb::facet::{AggregateVisibility, agg_window, combine_agg_window};
    use sea_orm_1_paradedb::hybrid::rrf_two_branch_sql;

    let facet_expr = agg_window(
        r#"{"terms":{"field":"category"}}"#,
        AggregateVisibility::Transaction,
    )
    .unwrap();
    let combined = combine_agg_window(facet_expr.clone());
    let (sql, _) = Query::select()
        .expr(facet_expr)
        .expr(combined)
        .from(Alias::new("mock_items"))
        .build(PostgresQueryBuilder);
    assert!(sql.contains("pdb.agg("));
    assert!(sql.contains("pdb.combine_agg("));

    let rrf = rrf_two_branch_sql(
        "mock_items",
        "id",
        "description",
        "running shoes",
        "embedding",
        &[0.1, 0.2, 0.3],
        60,
        10,
    )
    .unwrap();
    assert!(rrf.contains("WITH bm25 AS"));
    assert!(rrf.contains("FULL OUTER JOIN vec"));
    assert!(rrf.contains("pdb.all()"));
}

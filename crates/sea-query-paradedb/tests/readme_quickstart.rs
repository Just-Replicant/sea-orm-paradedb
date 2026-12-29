#![cfg(feature = "sea-query-1")]

use sea_query::{Alias, Expr, Order, PostgresQueryBuilder, Query};
use sea_query_paradedb::expr::ParadeDbExpr;
use sea_query_paradedb::scoring::{self, SnippetOptions};

fn scored_search_sql() -> Result<String, sea_query_paradedb::ValidationError> {
    let snippet = scoring::snippet("description", SnippetOptions::default().max_num_chars(120))?;
    let (sql, _values) = Query::select()
        .column(Alias::new("id"))
        .expr_as(scoring::score("id"), Alias::new("score"))
        .expr_as(snippet, Alias::new("snippet"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
        .order_by_expr(scoring::score("id"), Order::Desc)
        .limit(10)
        .build(PostgresQueryBuilder);
    Ok(sql)
}

#[test]
fn readme_quickstart_renders_score_and_snippet_sql() {
    let sql = scored_search_sql().unwrap();
    assert!(sql.contains("pdb.score"));
    assert!(sql.contains("pdb.snippet"));
    assert!(sql.contains("|||"));
}

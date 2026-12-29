# sea-query-paradedb

ParadeDB (`pg_search` 0.28.4+, targeting 0.28.4) SQL AST, tokenizers, index/synonym DDL, lexical search, scoring, snippets, and diagnostics builders for SeaQuery 1.0.

This crate has **zero async runtime, TLS, or `sqlx` dependency** and can be used standalone with `sea-query` or through [`sea-orm-paradedb`](https://docs.rs/sea-orm-paradedb).

- **MSRV**: Rust `1.94` (Edition 2024)
- **PostgreSQL / ParadeDB**: PG 15–19 with `pg_search` `0.28.4+`

## Installation

```toml
[dependencies]
sea-query = { version = "1.0", features = ["backend-postgres", "postgres-array", "with-json"] }
sea-query-paradedb = "0.3"
```

Enable the optional `vector` feature for `sea-query/postgres-vector` support (`VectorField` index DDL works without it).

## Quick example

```rust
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
```

## Highlights

- **Index & synonym DDL**: All 13 ParadeDB tokenizers, token filters, field options (`k1`, `b`, `pnorms`, `record`, `bitmap_postings`, `alias`, `columnar`, `expand_dots`), `CREATE INDEX ... USING paradedb`, `DROP INDEX`, `ALTER INDEX`, `REINDEX`, `CREATE EXTENSION`, and `pdb.synonym_rule` tables/indexes.
- **Lexical search**: Operators `@@@`, `|||`, `&&&`, `===`, `###`, `##`, `##>`, query builders (`all`, `empty`, `parse`, `parse_with_field`, `match*`, `term`, `term_set`, `fuzzy_term`, `phrase*`, `regex*`, `range`, `range_term`, `more_like_this`, `exists`, `expand`), RHS modifiers (`fuzzy`, `boost`, `const`, `slop`), and validated `BoundRange` casts.
- **Facets, vector ANN, hybrid RRF & joins (0.2.0)**: Typed `pdb.agg($1::jsonb)` standalone aggregates, `pdb.agg(...) OVER ()` window facets, `pdb.combine_agg`, vector distance operators (`<->`, `<=>`, `<#>`) with strict `ASC NULLS LAST` validation, unfiltered ANN builders, outer distance thresholds, hybrid Reciprocal Rank Fusion (`SUM("weight")::float8`), and `ParadeDB Join Scan` validators/helpers.
- **Scoring, snippets & diagnostics**: `pdb.score`, `pdb.explain_score`, `pdb.snippet`, `pdb.snippets`, `pdb.snippet_positions`, `EXPLAIN` builders, and all `pdb.*` metadata/verification/storage diagnostics.
- **Dual parity audit**: Vendored `api.json5` plus the ParadeDB 0.28.4+ SQL function reference covering all operators (including `<->`, `<=>`, `<#>`), `pdb.agg` / `pdb.combine_agg`, and tokenizers with zero deferred symbols. See `tests/phase4_parity_audit.rs` and `tests/phase5_parity_audit.rs`.

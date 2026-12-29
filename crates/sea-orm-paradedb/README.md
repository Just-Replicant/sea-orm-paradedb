# sea-orm-paradedb

ParadeDB (`pg_search` 0.28.4+, targeting 0.28.4) integration for SeaORM 2.0.

Re-exports the SQL AST, tokenizers, index/synonym DDL, lexical search, scoring, snippets, facets/aggregates, vector ANN, hybrid RRF, join pushdown, and diagnostics from [`sea-query-paradedb`](https://docs.rs/sea-query-paradedb), and adds ergonomic SeaORM 2.0 extension traits (`ParadeDbColumnExt`, `ParadeDbEntityExt`, `ParadeDbSelectExt`, `ParadeDbSchemaManagerExt`), async diagnostics, and optional `#[derive(ParadeDbSearchResult)]`.

- **MSRV**: Rust `1.94` (Edition 2024)
- **PostgreSQL / ParadeDB**: PG 15–19 with `pg_search` `0.28.4+`

## Installation

```toml
[dependencies]
sea-orm = { version = "2.0", features = ["sqlx-postgres", "runtime-tokio-rustls"] }
sea-orm-paradedb = { version = "0.3", features = ["macros"] }
```

Pick the TLS stack on `sea-orm` (`runtime-tokio-rustls` or `runtime-tokio-native-tls`). This crate never pulls a TLS stack into your dependency graph.

### Feature flags

| Feature | Default | Purpose |
| --- | --- | --- |
| `runtime-tokio` | yes | Enables SeaORM `sqlx-postgres` + `runtime-tokio` |
| `runtime` | via default | Alias for `runtime-tokio` |
| `migration` | yes | `ParadeDbSchemaManagerExt`, concurrent DDL helpers, and version-floor checks |
| `macros` | no | Re-exports `#[derive(ParadeDbSearchResult)]` from `sea-orm-paradedb-macros` |
| `vector` | no | Enables pgvector type support (`VectorField` DDL and `pdb.vector` helpers work without it) |

## Lexical search, scoring & snippets

Use `ParadeDbColumnExt` for ParadeDB operators (`pdb_match_any`, `pdb_match_all`, `pdb_term`, `pdb_phrase`, `pdb_search`, etc.) and `ParadeDbSelectExt` for `pdb_select_score`, `pdb_snippet_as`, `pdb_project`, and Top-K `LIMIT` enforcement (`pdb_limit`, `pdb_all_checked`, `pdb_into_model_checked`, `pdb_one_checked`).

Enable the `macros` feature and import `sea_orm_paradedb::ParadeDbSearchResult` once for both the derive macro and the mapping trait (supporting `score`, `explain_score`, `snippet`, `snippets`, `snippet_positions`, and `distance`).

BM25 corpus statistics include every indexed row, including rows hidden by PostgreSQL Row-Level Security (RLS) and dead rows until `VACUUM`.

## Facets & aggregates (`pdb.agg` / `pdb.combine_agg`)

- **Standalone aggregates**: `Select::pdb_agg_as` / `pdb_agg_filtered_as` emit `pdb.agg($1::jsonb[, '<visibility>']) [FILTER (WHERE ...)]` with the JSON spec bound as `jsonb`.
- **Window facets**: `Select::pdb_agg_over_as` / `pdb_agg_over_filtered_as` inline an escaped JSON literal inside `pdb.agg('...') [FILTER (WHERE ...)] OVER ()` for single-pass Top-K + facet queries.
- **Grouped cross-group facets**: `Select::pdb_combine_agg_over_as` / `pdb_combine_agg_over_filtered_as` emit `pdb.combine_agg(pdb.agg('...') [FILTER (WHERE ...)]) [FILTER (WHERE ...)] OVER ()` (rejecting `filter` aggregates in favor of `Agg::value_count`).
- **Opt-in aggregate pushdown**: Call `.pdb_all(key)` when a query has no other ParadeDB lexical predicate so ParadeDB can push down `pdb.agg` and SQL aggregates. All `pdb.agg` calls in one query must share a single `AggregateVisibility`.

## Vector ANN search & distance thresholds

- **Distance expressions & ordering**: Use `Column::try_cosine_distance` / `try_l2_distance` / `try_inner_product`, `Select::pdb_select_distance`, and `Select::pdb_order_by_distance` (which emits `ASC NULLS LAST`, requires indexed tiebreakers `<= 4`, and requires a non-zero `LIMIT` so ParadeDB uses the vector index).
- **Unfiltered ANN**: `Select::pdb_unfiltered_ann` supports both `UnfilteredAnnShape::NoWhere` (rejecting queries that already have a `WHERE` clause) and `UnfilteredAnnShape::PdbAll` (adding `WHERE key @@@ pdb.all()`).
- **Distance thresholds**: ParadeDB does not push distance predicates in `WHERE`. Take Top-K in the inner query and wrap it with `Select::pdb_filter_distance_threshold("distance", max_distance, inclusive)` (or `vector::filter_distance_threshold`).
- **Strict validation**: `validate_select_vector_order` rejects `DESC`, `NULLS FIRST`, missing `NULLS LAST`, `WHERE` distance predicates, and mixing `pdb.score` with vector distance `ORDER BY`.

## Hybrid Reciprocal Rank Fusion (RRF)

Combine BM25 lexical ranking and vector ANN ranking via `Entity::pdb_rrf()` (or `hybrid::rrf()`) and `hybrid::execute_rrf`:

- Each branch runs as its own Top-K CTE with `RANK() OVER (...)` and numeric weights (`1.0 / (k + "rank")`).
- The fused CTE emits `SUM("weight")::float8 AS "score"` so Rust callers decode `f64` directly via SeaORM `FromQueryResult`.

## Join pushdown (`ParadeDB Join Scan`)

Use `join::JoinPushdown`, `join::require_limit`, `join::score_sum`, and `join::outer_score_sum` (or `Select::pdb_join_require_limit` / `Select::pdb_join_validate`) to build and validate row-returning Top-K joins:

- Accepts either a ParadeDB lexical search predicate (every scored table must carry its own predicate) or, per ParadeDB 0.28.4+ join pushdown docs, a vector distance `ORDER BY` (`ASC NULLS LAST`) on `INNER` or `SEMI` joins.
- Enforces a top-level `LIMIT` for row-returning joins (aggregate-only joins may omit `LIMIT`).

## Diagnostics and `EXPLAIN` pushdown

Async helpers live in `sea_orm_paradedb::diagnostics`, including `explain`, `explain_with`, `version_info`, `indexes`, `verify_index`, and `verify_all_indexes`. Use `ExplainPlan::assert_paradedb_pushdown`, `assert_paradedb_aggregate_scan`, `assert_top_k_pushdown`, `assert_top_k_scan_count`, `assert_scores_enabled`, `uses_paradedb_join_scan`, and `uses_paradedb_aggregate_scan` to assert ParadeDB Custom Scan pushdown in integration tests.

## Examples

- `examples/mock_items_search.rs` — End-to-end lexical search, BM25 scoring, snippets, and `#[derive(ParadeDbSearchResult)]`.
- `examples/facets_vector_hybrid.rs` — End-to-end Phase 5 facets, `combine_agg`, vector ANN + outer distance threshold, hybrid RRF, and `ParadeDB Join Scan` with `EXPLAIN` verification.

## Migrations

```rust
use sea_orm_migration::prelude::*;
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_orm_paradedb::migration::{ParadeDbSchemaManagerExt, ensure_pg_search_ready};
use sea_orm_paradedb::tokenizer::{SimpleOptions, Tokenizer};

async fn up(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    manager.create_pg_search_extension().await?;
    ensure_pg_search_ready(manager.get_connection()).await?;
    manager
        .create_paradedb_index(
            ParadeDbIndex::create("search_idx")
                .on("mock_items")
                .key("id")
                .field(
                    ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                        SimpleOptions::default().stemmer("english"),
                    )),
                ),
        )
        .await?;
    Ok(())
}
```

`CREATE INDEX CONCURRENTLY`, `DROP INDEX CONCURRENTLY`, and `REINDEX INDEX CONCURRENTLY` cannot run inside a transaction. Set `MigrationTrait::use_transaction()` to `Some(false)`, or call `create_index_concurrently` on a `DatabaseConnection`. After a cancelled concurrent build, drop leftover invalid indexes with `drop_invalid_paradedb_indexes`.

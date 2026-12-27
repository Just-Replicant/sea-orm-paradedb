# sea-orm-paradedb

ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) integration for SeaORM 2.0.

Re-exports [`sea-query-paradedb`](https://docs.rs/sea-query-paradedb) and adds SeaORM entity/column lexical search traits, checked scoring and snippet `Select` helpers, async diagnostics + `EXPLAIN` pushdown assertions, and concurrent migration helpers.

- **MSRV**: Rust `1.94` (Edition 2024)
- **PostgreSQL / ParadeDB**: PG 15–19 with `pg_search` `0.28.1+`

## Installation & TLS policy

```toml
[dependencies]
sea-orm = { version = "2.0", features = ["sqlx-postgres", "runtime-tokio-rustls"] }
sea-orm-paradedb = { version = "0.1", features = ["macros"] }
```

`sea-orm-paradedb` enables `sea-orm/runtime-tokio` without choosing a TLS implementation. Select `tls-rustls` or `tls-native-tls` on your application's `sea-orm` or `sqlx` dependency so only one TLS stack is compiled.

## Features

| Feature | Default | Purpose |
| --- | --- | --- |
| `runtime-tokio` | yes | Enables SeaORM `sqlx-postgres` + Tokio |
| `runtime` | via default | Alias for `runtime-tokio` |
| `migration` | yes | `ParadeDbSchemaManagerExt`, concurrent DDL helpers, and version-floor checks |
| `vector` | no | Optional SeaORM/SeaQuery pgvector type support (`VectorField` DDL works without this feature) |
| `macros` | no | Re-exports `#[derive(ParadeDbSearchResult)]` from `sea-orm-paradedb-macros` |

## Examples

- `examples/build_index_sql.rs` — `CREATE INDEX ... USING paradedb` DDL generation
- `examples/lexical_search.rs` — operators, modifiers, ranges, proximity, and synonyms
- `examples/scoring_snippets_diagnostics.rs` — `ParadeDbSelectExt` scoring, snippets, and diagnostics
- `examples/mock_items_search.rs` — full `mock_items` workflow with `#[derive(ParadeDbSearchResult)]` and `EXPLAIN` pushdown. Requires `--all-features`. Prints SQL unless `PARADEDB_TEST_URL` is set, then runs against that database.

`ParadeDbSearchResult` names both the mapping trait and the derive macro. Enable `macros` and import `sea_orm_paradedb::ParadeDbSearchResult` once.

## Scoring, snippets, and BM25 visibility

`pdb.score` and snippets require a ParadeDB operator on the same table and a top-level `LIMIT`. Highlighting rejects fuzzy queries (including `pdb.parse("shose~2")`). SeaORM's `Select::all` bypasses these checks; fetch scored or highlighted queries with `pdb_all_checked`, `pdb_into_model_checked`, `pdb_one_checked`, or `pdb_checked`.

BM25 corpus statistics include every indexed row, including rows hidden by PostgreSQL Row-Level Security (RLS) and dead rows until `VACUUM`.

## Diagnostics and `EXPLAIN` pushdown

Async helpers live in `sea_orm_paradedb::diagnostics`, including `explain`, `explain_with`, `version_info`, `indexes`, `verify_index`, and `verify_all_indexes`. Use `ExplainPlan::assert_paradedb_pushdown`, `assert_top_k_pushdown`, and `assert_scores_enabled` to assert ParadeDB Custom Scan pushdown in integration tests.

## Quick start

The workspace README, `examples/mock_items_search.rs`, and `tests/readme_quickstart.rs` show the full `mock_items` search. Enable the `macros` feature and import `sea_orm_paradedb::ParadeDbSearchResult` once for both the derive macro and the mapping trait.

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

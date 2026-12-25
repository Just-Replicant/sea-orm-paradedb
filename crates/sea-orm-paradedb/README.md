# sea-orm-paradedb

ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) integration for SeaORM 2.0.

Re-exports [`sea-query-paradedb`](https://docs.rs/sea-query-paradedb) and, with the default `migration` feature, adds `ParadeDbSchemaManagerExt`.

## Features

| Feature | Default | Purpose |
| --- | --- | --- |
| `runtime-tokio` | yes | Enables SeaORM `sqlx-postgres` + Tokio |
| `runtime` | via default | Alias for `runtime-tokio` |
| `migration` | yes | Schema manager helpers and concurrent DDL |
| `vector` | no | Optional SeaORM/SeaQuery pgvector type support. `VectorField` DDL works without this feature |
| `macros` | no | Re-exports `sea-orm-paradedb-macros` |

## Scoring, snippets, and diagnostics

See `examples/scoring_snippets_diagnostics.rs` for a complete `ParadeDbSelectExt` query. Score helpers return `Result` and require a ParadeDB predicate first.

`pdb.score` and snippets require a ParadeDB operator on the same table. Highlighting is unsupported for fuzzy queries. Pair scored or highlighted queries with a top-level `LIMIT`. SeaORM `Select::all` does not run those checks; fetch with `pdb_all_checked`, `pdb_into_model_checked`, `pdb_one_checked`, or `pdb_checked`. Selecting `pdb.score` without score order still requires `LIMIT`. BM25 statistics include rows hidden by RLS and dead rows until `VACUUM`. Enable the `macros` feature for `#[derive(ParadeDbSearchResult)]`, then call `pdb_project` to select the generated aliases.

Async helpers live in `sea_orm_paradedb::diagnostics`, including `explain`, `version_info`, `indexes`, and `verify_index`. The prelude re-exports `explain` and `version_info`.

## Lexical search

```rust
use sea_query::{Expr, ExprTrait};
use sea_orm_paradedb::prelude::*;

let filter = Expr::col("description").pdb_match_any(fuzzy("runing shose", 2)?);
let rating = Expr::col("rating").pdb_search(range(
    BoundRange::int4(RangeLimit::Inclusive(4), RangeLimit::Inclusive(5))?,
));
```

The prelude exports the Phase 2 search builders, including `parse`, `match_query`, `regex`, `exists`, and `range`. `pdb.parse` is capped at 512 characters. `::pdb.boost` accepts finite factors in `-2048..=2048`. `pdb.exists()` requires `columnar=true` on the searched field. Range helpers bind a validated `BoundRange`. Numeric membership uses `pdb_term_set`, not `===`. Entity `pdb_search` qualifies the table with `schema_name` when one is set.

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
                .on("items")
                .key("id")
                .field(
                    ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                        SimpleOptions::default().stemmer("english"),
                    )),
                ),
        )
        .await
}
```

Vector indexes that `partition_by` a scalar column set `paradedb.vector_allow_scalar_partition` for the `CREATE INDEX` statement and reset it afterwards, including when the statement fails.

`CREATE INDEX CONCURRENTLY`, `DROP INDEX CONCURRENTLY`, and `REINDEX INDEX CONCURRENTLY` cannot run inside a transaction. Set `MigrationTrait::use_transaction()` to `Some(false)`, or call `create_index_concurrently` on a `DatabaseConnection`. After a cancelled concurrent build, drop leftover invalid indexes with `drop_invalid_paradedb_indexes`.

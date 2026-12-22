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

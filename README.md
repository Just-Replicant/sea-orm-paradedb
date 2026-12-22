# sea-orm-paradedb

ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) integration for SeaORM 2.0 and SeaQuery 1.0.

This workspace publishes three crates:

| Crate | Role |
| --- | --- |
| [`sea-query-paradedb`](crates/sea-query-paradedb) | Tokenizers, index DDL, and synonym DDL with no async runtime |
| [`sea-orm-paradedb`](crates/sea-orm-paradedb) | SeaORM 2.0 facade and migration helpers |
| [`sea-orm-paradedb-macros`](crates/sea-orm-paradedb-macros) | Derive macros for later search-result mapping |

## Phase 1 surface

- All 13 ParadeDB tokenizers, token filters, and field options
- `CREATE INDEX ... USING paradedb`, `DROP INDEX`, `ALTER INDEX`, `REINDEX`
- `CREATE EXTENSION IF NOT EXISTS pg_search`
- Synonym tables (`pdb.synonym_rule`) and matching tokenizer indexes
- `ParadeDbSchemaManagerExt` plus concurrent helpers that refuse to run inside a transaction
- Version-floor checks against `pg_extension.extversion`
- Vector scalar partitions that `SET` and then `RESET` `paradedb.vector_allow_scalar_partition`

PostgreSQL creates a ParadeDB index in the same schema as the target table. Qualify the table with `.on((schema, table))`. `CREATE INDEX` names themselves stay unqualified.

```rust
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_orm_paradedb::tokenizer::{SimpleOptions, Tokenizer};

let sql = ParadeDbIndex::create("search_idx")
    .on("items")
    .key("id")
    .field(
        ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
            SimpleOptions::default().stemmer("english"),
        )),
    )
    .search_tokenizer(Tokenizer::simple(SimpleOptions::default().stemmer("english")))
    .build_sql()?;
```

`partition_by` takes typed columns:

```rust
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};

let sql = ParadeDbIndex::create("tenant_idx")
    .on("items")
    .key("id")
    .field(ParadeDbField::col("description"))
    .partition_by(["tenant_id"])
    .build_sql()?;
```

Use [`VectorField::col`](https://docs.rs/sea-query-paradedb/latest/sea_query_paradedb/indexing/struct.VectorField.html#method.col) for native `pdb.vector(N)` columns and [`VectorField::pgvector_col`](https://docs.rs/sea-query-paradedb/latest/sea_query_paradedb/indexing/struct.VectorField.html#method.pgvector_col) for pgvector `vector(N)` columns. The optional `vector` feature enables SeaORM/SeaQuery pgvector type support; `VectorField` DDL works without it.

Concurrent index builds must run outside a transaction:

```rust
impl MigrationTrait for RebuildSearchIndex {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }
}
```

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo test --workspace --all-features --doc
cargo deny check
```

Live ParadeDB tests are ignored by default and require `pg_search` 0.28.1 or later:

```sh
PARADEDB_TEST_URL=postgres://db:db@localhost:5432/sea_orm_paradedb_test \
  cargo test -p sea-orm-paradedb --test live_pg17 -- --ignored --nocapture
```

MSRV is Rust 1.94. License: MIT.

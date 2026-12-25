# sea-orm-paradedb

ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) integration for SeaORM 2.0 and SeaQuery 1.0.

This workspace publishes three crates:

| Crate | Role |
| --- | --- |
| [`sea-query-paradedb`](crates/sea-query-paradedb) | Tokenizers, index DDL, and synonym DDL with no async runtime |
| [`sea-orm-paradedb`](crates/sea-orm-paradedb) | SeaORM 2.0 facade and migration helpers |
| [`sea-orm-paradedb-macros`](crates/sea-orm-paradedb-macros) | `#[derive(ParadeDbSearchResult)]` for score and snippet result mapping |

## Phase 3 surface

- `pdb.score`, `pdb.explain_score`, and highlighting through `pdb.snippet`, `pdb.snippets`, and `pdb.snippet_positions`
- Quoted `"limit"` / `"offset"` snippet options, fuzzy-highlighting rejection, and Top-K `LIMIT` checks
- `ParadeDbSelectExt` score order, snippet projection, `pdb_limit`, and checked fetch helpers
- `diagnostics::explain` plus the `pdb.*` index, verify, vector, merge, and version helpers
- BM25 scores use corpus statistics from every indexed row, including rows hidden by RLS and dead rows until `VACUUM`

```rust
use sea_query::{Expr, ExprTrait, PostgresQueryBuilder, Query};
use sea_orm_paradedb::expr::ParadeDbExpr;
use sea_orm_paradedb::search::{self, SnippetOptions};

let snippet = search::snippet("description", SnippetOptions::default().max_num_chars(120))?;
let (sql, _) = Query::select()
    .expr_as(search::score("id"), "score")
    .expr_as(snippet, "snippet")
    .from("mock_items")
    .and_where(Expr::col("description").pdb_match_any("running shoes"))
    .limit(10)
    .build(PostgresQueryBuilder);
```

Highlighting requires a ParadeDB predicate, rejects fuzzy queries (including `pdb.parse("shose~2")`), and needs a top-level `LIMIT`. Selecting `pdb.score` without `ORDER BY pdb.score(...)` still requires `LIMIT`. Fetch scored or highlighted SeaORM queries with `pdb_all_checked`, `pdb_into_model_checked`, or `pdb_checked`. `pdb_project` adds the aliases declared by `#[derive(ParadeDbSearchResult)]`. Decode `pdb.snippet_positions` through `to_jsonb(...)` and `decode_snippet_positions`.

## Phase 2 surface

- Lexical operators `@@@`, `|||`, `&&&`, `===`, `###`, `##`, `##>`
- Query builders for parse, match, phrase, regex, range, term set, More Like This, exists, and synonym expand
- RHS modifiers `fuzzy`, `boost` (`-2048..=2048`), `const`, `slop`, and search-time tokenizer casts
- Bound PostgreSQL ranges via `BoundRange` (`pdb.range($1::int4range)`), including exact decimal, date, and timestamp bounds
- `pdb.parse` stays strict by default and is capped at 512 characters

```rust
use sea_query::{Expr, ExprTrait};
use sea_orm_paradedb::prelude::*;

let shoes = Expr::col("description").pdb_match_any("running shoes");
let rating = Expr::col("rating").pdb_search(range(
    BoundRange::int4(RangeLimit::Inclusive(4), RangeLimit::Inclusive(5))?,
));
```

`pdb.exists()` requires the searched field to be indexed with `columnar=true`. Range helpers bind a validated `BoundRange` and cast it to an allowlisted PostgreSQL range type. Numeric membership uses `pdb_term_set`, not `===`.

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

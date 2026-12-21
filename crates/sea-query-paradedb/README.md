# sea-query-paradedb

ParadeDB (`pg_search` 0.28.3+) SQL AST, tokenizers, and index DDL builders for SeaQuery 1.0.

This crate has no async runtime or `sqlx` dependency. Use it directly with SeaQuery, or through [`sea-orm-paradedb`](https://docs.rs/sea-orm-paradedb).

## Tokenizers

Field casts quote tokenizer arguments. The `search_tokenizer` index option uses ParadeDB's unquoted form:

```rust
use sea_query_paradedb::tokenizer::{SimpleOptions, Tokenizer};

let field = Tokenizer::simple(SimpleOptions::default().stemmer("english"))
    .to_sql_cast()?;
// pdb.simple('stemmer=english')

let search = Tokenizer::simple(SimpleOptions::default().stemmer("english"))
    .to_search_tokenizer_value()?;
// simple(stemmer=english)
```

## Index DDL

```rust
use sea_query_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_query_paradedb::tokenizer::{LiteralOptions, SimpleOptions, Tokenizer};

let sql = ParadeDbIndex::create("search_idx")
    .on("items")
    .if_not_exists()
    .key("id")
    .field(
        ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
            SimpleOptions::default().stemmer("english"),
        )),
    )
    .field(
        ParadeDbField::col("category")
            .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
    )
    .build_sql()?;
```

`build_sql` returns [`ValidationError`](https://docs.rs/sea-query-paradedb/latest/sea_query_paradedb/enum.ValidationError.html) for invalid tokenizers, BM25 parameters, vector options, and partial-index predicates.

Vendored ParadeDB API names live in `api.json5`.

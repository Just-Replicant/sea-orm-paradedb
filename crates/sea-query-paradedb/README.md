# sea-query-paradedb

ParadeDB (`pg_search` 0.28.1+, targeting 0.28.3) SQL AST, tokenizers, and index DDL builders for SeaQuery 1.0.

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

`partition_by(["tenant_id", "org_id"])` renders `partition_by = 'tenant_id, org_id'`. Call `unpartitioned()` to emit `partition_by = ''`.

Use `VectorField::col` for native `pdb.vector(N)` columns (`pdb.vector_*_ops`) and `VectorField::pgvector_col` for pgvector `vector(N)` columns (`vector_*_ops`). Those operator classes are not interchangeable.

`build_sql` returns [`ValidationError`](https://docs.rs/sea-query-paradedb/latest/sea_query_paradedb/enum.ValidationError.html) for invalid tokenizers, BM25 parameters, vector options, layer sizes, and partial-index predicates.

## Scoring, snippets, and diagnostics

```rust
use sea_query::{Expr, ExprTrait, PostgresQueryBuilder, Query};
use sea_query_paradedb::expr::ParadeDbExpr;
use sea_query_paradedb::search::{self, SnippetOptions};

let snippet = search::snippet("description", SnippetOptions::default().max_num_chars(120))?;
let (sql, _) = Query::select()
    .expr_as(search::score("id"), "score")
    .expr_as(snippet, "snippet")
    .from("mock_items")
    .and_where(Expr::col("description").pdb_match_any("shoes"))
    .limit(5)
    .build(PostgresQueryBuilder);
```

Snippet `"limit"` and `"offset"` are quoted identifiers. `validate_select_for_snippet` rejects fuzzy queries, including bound `pdb.parse` / `pdb.parse_with_field` text such as `shose~2`. Fuzzy detection inspects only those parse arguments, so a `~` in a snippet tag or another bound string does not reject highlighting. SQL comments are ignored when scanning for operators and `LIMIT`. `validate_select_limit` requires a top-level `LIMIT` for scored or highlighted queries, including a selected `pdb.score` without `ORDER BY`. Diagnostic SQL builders live in `sea_query_paradedb::diagnostics`. `EXPLAIN (BUFFERS)` requires `ANALYZE` on PostgreSQL 15–17.

## Lexical search

```rust
use sea_query::{Expr, ExprTrait};
use sea_query_paradedb::range::{BoundRange, RangeLimit};
use sea_query_paradedb::search::{self, MatchOptions, ParseOptions};
use sea_query_paradedb::tokenizer::{Tokenizer, WhitespaceOptions};
use sea_query_paradedb::ParadeDbExpr;

let predicate = Expr::col("description").pdb_search(
    search::match_query(
        "running shoes",
        MatchOptions::default()
            .tokenizer(Tokenizer::whitespace(WhitespaceOptions::default())),
    )?,
);
let rating = Expr::col("rating").pdb_search(search::range(
    BoundRange::int4(RangeLimit::Inclusive(4), RangeLimit::Inclusive(5))?,
));
let parsed = search::parse("description:shoes", ParseOptions::default())?;
```

`pdb.parse` defaults to strict parsing and a 512-character cap. Regex patterns are capped at 512 characters. `::pdb.boost` accepts finite factors in `-2048..=2048`. `pdb.exists()` requires the searched field to be indexed with `columnar=true`. Range helpers bind a validated `BoundRange` as text and cast it to an allowlisted range type. Date, timestamp, and decimal bounds are validated before SQL is built. Match, phrase, proximity, and synonym expand builders reject empty query text. Numeric membership uses `pdb.term_set`, not `===`. `range_expr` / `range_term_expr` remain available for a pre-typed range expression.

Vendored ParadeDB API names live in `api.json5`.

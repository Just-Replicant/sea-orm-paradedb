# sea-orm-paradedb

ParadeDB (`pg_search` 0.28.4+, targeting 0.28.4) integration for SeaORM 2.0 and SeaQuery 1.0.

This workspace publishes four crates:

| Crate | Role |
| --- | --- |
| [`sea-query-paradedb`](crates/sea-query-paradedb) | Zero-async SQL AST, tokenizers, index/synonym DDL, scoring, snippets, and diagnostics for SeaQuery 1.0 |
| [`sea-orm-paradedb`](crates/sea-orm-paradedb) | SeaORM 2.0 facade, `ParadeDbColumnExt`, `ParadeDbSelectExt`, async diagnostics, and migration helpers |
| [`sea-orm-paradedb-macros`](crates/sea-orm-paradedb-macros) | `#[derive(ParadeDbSearchResult)]`, `#[derive(ParadeDbIndex)]`, and `#[derive(ParadeDbEntity)]` |
| [`sea-orm-1-paradedb`](crates/sea-orm-1-paradedb) | SeaORM 1.1 / SeaQuery 0.32 compatibility bridge |

## Requirements & MSRV

- **MSRV**: Rust `1.94` (Edition 2024)
- **PostgreSQL**: 15, 16, 17, 18, or 19
- **ParadeDB**: `pg_search` `0.28.4+` (tested against `paradedb/paradedb:0.28.4-pg17` on PRs and PG 15–19 nightly)

## Installation

```toml
[dependencies]
sea-orm = { version = "2.0", features = ["sqlx-postgres", "runtime-tokio-rustls"] }
sea-orm-paradedb = { version = "0.3", features = ["macros"] }
```

### Feature flags (`sea-orm-paradedb`)

| Feature | Default | Purpose |
| --- | --- | --- |
| `runtime-tokio` | yes | Enables SeaORM `sqlx-postgres` + `runtime-tokio` (without picking a TLS stack) |
| `runtime` | via default | Alias for `runtime-tokio` |
| `migration` | yes | `ParadeDbSchemaManagerExt`, concurrent DDL helpers, and version-floor checks |
| `macros` | no | Re-exports `#[derive(ParadeDbSearchResult)]` from `sea-orm-paradedb-macros` |
| `vector` | no | Optional pgvector type support (`VectorField` DDL works without this feature) |

### TLS policy

`sea-orm-paradedb` deliberately enables `sea-orm/runtime-tokio` **without** selecting `tls-rustls` or `tls-native-tls`. Choose your application's TLS backend once on your own `sea-orm` or `sqlx` dependency (for example `sea-orm = { version = "2.0", features = ["runtime-tokio-rustls"] }`) to avoid pulling duplicate TLS stacks into your binary.

## Quick start (`mock_items` search)

```rust
use sea_orm::{DatabaseConnection, EntityTrait, FromQueryResult, QueryFilter};
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::tokenizer::{SimpleOptions, Tokenizer};

mod mock_items {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "mock_items")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub description: String,
        pub rating: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Clone, Debug, FromQueryResult, ParadeDbSearchResult)]
struct MockItemHit {
    id: i32,
    description: String,
    #[paradedb(score)]
    score: f32,
    #[paradedb(snippet)]
    snippet: Option<String>,
}

async fn search_mock_items(
    db: &DatabaseConnection,
) -> Result<Vec<MockItemHit>, Box<dyn std::error::Error>> {
    let _ddl = ParadeDbIndex::create("mock_items_search_idx")
        .on("mock_items")
        .key("id")
        .field(
            ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .field(ParadeDbField::col("rating"))
        .build_sql()?;

    let rating = BoundRange::int4(RangeLimit::Inclusive(4), RangeLimit::Inclusive(5))?;
    let select = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
        .filter(mock_items::Column::Rating.pdb_search(range(rating)))
        .pdb_project::<MockItemHit>(
            mock_items::Column::Id,
            mock_items::Column::Description,
            ParadeDbProjection::default().snippet(
                SnippetOptions::default()
                    .start_tag("<mark>")
                    .end_tag("</mark>")
                    .max_num_chars(120),
            ),
        )?
        .pdb_order_by_score_desc_with_tiebreak(mock_items::Column::Id, mock_items::Column::Id)?
        .pdb_limit(10)?;

    Ok(select.pdb_into_model_checked(db).await?)
}
```

`ParadeDbSearchResult` is both the result-mapping trait and, with the `macros` feature, the derive macro. One import brings both into scope. The compiling version of this search lives in `crates/sea-orm-paradedb/examples/mock_items_search.rs`.

Run the full example locally. Without `PARADEDB_TEST_URL` it prints SQL; with the URL it creates the fixture, runs the scored search, and asserts Top-K pushdown.

PowerShell:

```powershell
cargo run -p sea-orm-paradedb --example mock_items_search --all-features
$env:PARADEDB_TEST_URL='postgres://db:db@127.0.0.1:5432/sea_orm_paradedb_test'
cargo run -p sea-orm-paradedb --example mock_items_search --all-features
```

Unix shells:

```sh
cargo run -p sea-orm-paradedb --example mock_items_search --all-features
PARADEDB_TEST_URL=postgres://db:db@127.0.0.1:5432/sea_orm_paradedb_test \
  cargo run -p sea-orm-paradedb --example mock_items_search --all-features
```

## Key behavioral rules

- **BM25 score visibility**: ParadeDB computes BM25 corpus statistics across every indexed document, including rows hidden by PostgreSQL Row-Level Security (RLS) and dead tuples until `VACUUM` cleans them up. Do not treat raw BM25 scores as tenant-isolated statistics.
- **Highlighting & Top-K `LIMIT`**: `pdb.score` and snippets require a ParadeDB operator on the same table and a top-level `LIMIT`. Highlighting rejects fuzzy queries (including `pdb.parse("shose~2")`). Fetch scored or highlighted SeaORM queries through `pdb_all_checked`, `pdb_into_model_checked`, `pdb_one_checked`, or `pdb_checked`.
- **Concurrent DDL**: `CREATE INDEX CONCURRENTLY`, `DROP INDEX CONCURRENTLY`, and `REINDEX INDEX CONCURRENTLY` cannot run inside a transaction. Set `MigrationTrait::use_transaction()` to `Some(false)` or use the non-transactional helpers in `sea_orm_paradedb::migration`.
- **EXPLAIN pushdown verification**: Use `sea_orm_paradedb::diagnostics::explain` / `explain_with` and `ExplainPlan::assert_paradedb_pushdown`, `assert_top_k_pushdown`, and `assert_scores_enabled` to verify ParadeDB Custom Scan pushdown and guard against `Seq Scan` fallbacks.

## 0.2.0 scope

- **0.1.0 foundation**: All 13 ParadeDB tokenizers, token filters, index/synonym DDL, concurrent migrations, lexical search operators (`@@@`, `|||`, `&&&`, `===`, `###`, `##`, `##>`), query builders, RHS modifiers, proximity, synonyms, BM25 scoring, snippet highlighting, `#[derive(ParadeDbSearchResult)]`, diagnostics, `EXPLAIN` pushdown verification, and dual parity audit (`api.json5` + full ParadeDB SQL function reference).
- **0.2.0 additions (Phase 5)**:
  - **Facets & Aggregates**: Typed `pdb.agg($1::jsonb)` standalone aggregates, `pdb.agg(...) OVER ()` window facets, grouped `pdb.combine_agg(pdb.agg(...)) OVER ()`, `AggregateVisibility` enforcement, and opt-in aggregate pushdown (`.pdb_all(key)`).
  - **Vector ANN Search**: Vector distance operators (`<->`, `<=>`, `<#>`), strict `ASC NULLS LAST` `ORDER BY` validation, both unfiltered ANN shapes (`UnfilteredAnnShape::NoWhere` rejecting existing `WHERE` clauses and `UnfilteredAnnShape::PdbAll`), outer-query distance thresholds (`vector::filter_distance_threshold`), and `#[paradedb(distance)]` projection.
  - **Hybrid Search (RRF)**: CTE-based Reciprocal Rank Fusion (`hybrid::rrf()` / `Entity::pdb_rrf()` / `execute_rrf`) combining BM25 and vector branches with `SUM("weight")::float8` score decoding.
  - **Join Pushdown**: `JoinPushdown`, `join::require_limit`, `join::score_sum`, and `join::outer_score_sum` supporting lexical predicates and ParadeDB 0.28.3 vector distance `ORDER BY` on `INNER` / `SEMI` joins. See `examples/facets_vector_hybrid.rs`.

## Testing & Verification

PowerShell:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
$env:RUSTDOCFLAGS='-D warnings'
cargo doc --workspace --no-deps --all-features
cargo test --workspace --all-features
cargo test --workspace --all-features --doc
cargo deny check
```

Unix shells:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
cargo test --workspace --all-features
cargo test --workspace --all-features --doc
cargo deny check
```

Live ParadeDB integration and `EXPLAIN` pushdown tests.

PowerShell:

```powershell
$env:PARADEDB_TEST_URL='postgres://db:db@127.0.0.1:5432/sea_orm_paradedb_test'
cargo test -p sea-orm-paradedb --test live_pg17 --all-features -- --ignored --nocapture
```

Unix shells:

```sh
PARADEDB_TEST_URL=postgres://db:db@127.0.0.1:5432/sea_orm_paradedb_test \
  cargo test -p sea-orm-paradedb --test live_pg17 --all-features -- --ignored --nocapture
```

Set `PARADEDB_REQUIRE_FLOOR=1` to fail when `pg_search` is below `0.28.1`. CI does this. Local instances below the floor skip `pdb.*` diagnostics and the `pdb.more_like_this` document query.

## Publishing to crates.io

`0.2.0` is published for `sea-query-paradedb`, `sea-orm-paradedb-macros`, and `sea-orm-paradedb`. Later releases go through release-plz on `main`. Tags use `{{ package }}-v{{ version }}`. crates.io trusted publishing is enabled, so the release workflow does not use `CARGO_REGISTRY_TOKEN`.

## License

MIT. See [`LICENSE`](LICENSE).

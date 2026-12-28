# sea-orm-paradedb: Architecture & Implementation Plan

Best-practice blueprint for the published Rust ParadeDB integration crates for SeaORM 2.0 and SeaQuery 1.0. This repository is the published project: `sea-query-paradedb`, `sea-orm-paradedb-macros`, and `sea-orm-paradedb`. The design follows ParadeDB's official ORM integrations (especially drizzle-paradedb) and `pg_search` 0.28.3 SQL syntax on PostgreSQL 15–19. NestRS 7.0.16 lives in the companion plan [`nest-rs-paradedb-plan.md`](nest-rs-paradedb-plan.md) and starts after `sea-orm-paradedb` 0.2.0 is on crates.io.

**Sources:**

- https://github.com/orgs/paradedb/repositories
- https://github.com/paradedb/drizzle-paradedb
- https://github.com/paradedb/sqlalchemy-paradedb
- https://github.com/paradedb/django-paradedb
- https://github.com/paradedb/rails-paradedb/blob/main/api.json5
- https://www.paradedb.com/docs/reference/operators-and-functions
- https://www.paradedb.com/docs/reference/sql-functions
- https://www.paradedb.com/docs/reference/indexing/create-index
- https://www.paradedb.com/docs/reference/indexing/field-types/json
- https://www.paradedb.com/docs/reference/indexing/field-types/vector
- https://www.paradedb.com/docs/reference/indexing/indexing-partial
- https://www.paradedb.com/docs/reference/configuration
- https://www.paradedb.com/docs/reference/filtering-and-sorting/top-k
- https://www.paradedb.com/docs/reference/vector/querying
- https://www.paradedb.com/docs/reference/full-text/highlight
- https://www.paradedb.com/docs/reference/full-text/more-like-this
- https://www.paradedb.com/docs/reference/full-text/score
- https://www.paradedb.com/docs/reference/full-text/query-parser
- https://www.paradedb.com/docs/reference/full-text/all
- https://www.paradedb.com/docs/reference/full-text/synonyms/getting-started
- https://www.paradedb.com/docs/reference/aggregates/overview
- https://www.paradedb.com/docs/reference/aggregates/limitations
- https://www.paradedb.com/docs/reference/hybrid/rrf
- https://www.paradedb.com/docs/reference/joins/overview
- https://www.paradedb.com/docs/operate/index-maintenance/reindexing
- https://www.paradedb.com/docs/operate/deploy/self-hosted/extension
- https://www.paradedb.com/docs/concepts/limitations
- https://crates.io/crates/sea-orm
- https://crates.io/crates/sea-query
- https://www.nuget.org/packages/ParadeDB.EntityFrameworkCore
- https://docs.rs/sea-orm-migration/2.0.4/sea_orm_migration/prelude/
- https://release-plz.dev/docs/github/quickstart

## Table of Contents

- [1. ParadeDB Official ORM Landscape](#1-paradedb-official-orm-landscape)
- [2. Lessons Adopted from drizzle-paradedb](#2-lessons-adopted-from-drizzle-paradedb)
- [3. Crate Naming, Workspace & Version Strategy](#3-crate-naming-workspace--version-strategy)
- [4. Layered Architecture](#4-layered-architecture)
- [5. Idiomatic Rust API Surface](#5-idiomatic-rust-api-surface)
- [6. SeaQuery 1.0 DDL Gap & Migration Builder](#6-seaquery-10-ddl-gap--migration-builder)
- [7. Reference Rust Examples](#7-reference-rust-examples)
- [8. Testing, CI & Parity Governance](#8-testing-ci--parity-governance)
- [9. Companion Boundary](#9-companion-boundary)
- [10. Operations Notes](#10-operations-notes)
- [11. Phased Implementation Roadmap](#11-phased-implementation-roadmap)
- [12. Publishing with release-plz](#12-publishing-with-release-plz)
- [13. Out of Scope](#13-out-of-scope)

## 1. ParadeDB Official ORM Landscape

| Repository | Package | Stack | Module / API Shape | Baseline |
| --- | --- | --- | --- | --- |
| drizzle-paradedb | `@paradedb/drizzle-paradedb` (0.15.0) | TypeScript · Drizzle ORM 1.0+ · Node 22.12+ | search, indexing, tokenizer, diagnostics (4-module facade) | PG 15+ · `pg_search` 0.28.1+ |
| sqlalchemy-paradedb | `sqlalchemy-paradedb` (0.22.0) | Python 3.11+ · SQLAlchemy 2.1+ | search, indexing, tokenizer, vector, facets, diagnostics, alembic | PG 15+ · `pg_search` 0.28.1+ |
| django-paradedb | `django-paradedb` (0.22.0) | Python 3.11+ · Django 4.2+ | ParadeDB / Regex expressions, ParadeDBIndex, vector, diagnostics | PG 15+ · `pg_search` 0.28.1+ |
| rails-paradedb | `rails-paradedb` (0.21.0) | Ruby 3.4+ · Rails 7.2+ | ActiveRecord `.search` / `.nearest` scopes, `add_paradedb_index`, `api.json5` | PG 15+ · `pg_search` 0.28.1+ |
| efcore-paradedb | NuGet `ParadeDB.EntityFrameworkCore` **0.12.0** (21 Dec 2026) | C# · .NET 10+ / EF Core 10+ | `EF.Functions.*`, `PdbQuery`, `CreateParadeDbIndexAsync`, Diagnostics | PG 15+ · `pg_search` 0.28.1+ |
| prisma-paradedb | `@paradedb/prisma-paradedb` is WIP | TypeScript | Starter code only; not ready for public consumption | — |
| prisma/orm-extension-paradedb | `@prisma/orm-extension-paradedb` | TypeScript · Prisma ORM 8 | BM25 match/score helpers on Prisma Client | PG + `pg_search` |

Official ParadeDB ORM integrations under https://github.com/paradedb use the `<orm>-paradedb` naming convention, ship under the MIT license, and target PostgreSQL 15+. Current ParadeDB install docs support PostgreSQL 15 through 19. Current official ORM READMEs list `pg_search` 0.28.1+ as their floor. This crate targets 0.28.3 so vector, synonym, and 0.28 index options are first-class. Pin the stable 0.28.3 image. Track 0.29 pre-releases separately; keep CI on the stable image.

Parity uses two layers:

1. **Cross-ORM subset:** vendor `rails-paradedb` `api.json5`. The current manifest lists **10 operators**, **29 `pdb.*` functions**, and **19 `pdb.*` types/tokenizers**. Recount from the checked-in file; never hard-code a stale total.
2. **Full SQL surface:** every user-facing function, cast, and diagnostic on the ParadeDB [SQL Function Reference](https://www.paradedb.com/docs/reference/sql-functions) and [Operator Reference](https://www.paradedb.com/docs/reference/operators-and-functions). `api.json5` omits many of those names, including `pdb.empty`, `pdb.match`, `pdb.match_disjunction`, `pdb.match_conjunction`, `pdb.term`, `pdb.phrase`, `pdb.range`, `pdb.fuzzy_term`, proximity builders, `pdb.schema`, `pdb.index_fields`, `pdb.index_info`, `pdb.version_info`, `pdb.vector_clusters`, `pdb.merge_info`, and `pdb.vacuum_info`. The SQL Function Reference also lists `pdb.vector_dims`, `pdb.layer_sizes`, `pdb.background_layer_sizes`, `pdb.combined_layer_sizes`, `pdb.storage_info`, `pdb.page_info`, `pdb.find_ctid`, and `pdb.merge_lock_garbage_collect`. Keep `pdb.explain_score`, `pdb.expand`, and `pdb.synonym_expansion` on the parity walk; they are documented on the scoring and synonym pages. Implement the full surface. Keep `api.json5` as the shared subset check.

Prisma coverage lives in two places: `paradedb/prisma-paradedb` is marked WIP, and the published Prisma package is `@prisma/orm-extension-paradedb` (Apache-2.0).

## 2. Lessons Adopted from drizzle-paradedb

- **4-Module Facade — Clean namespace split in `src/index.ts`**  
  drizzle-paradedb exports four top-level namespaces (`search`, `indexing`, `tokenizer`, `diagnostics`). SeaORM mirrors this layout plus a prelude for extension traits.
- **Keyword Quoting — Quote reserved Postgres named args on every snippet function**  
  In `drizzle-paradedb/src/sql.ts`, `namedArgs()` quotes `limit` and `offset` as SQL identifiers (`"limit" => $1`, `"offset" => $2`) because both are reserved Postgres keywords. Apply that quoting to `pdb.snippet`, `pdb.snippets`, and `pdb.snippet_positions`.
- **Window Facets — Inline JSON literals in `OVER ()` and support `AggregateVisibility`**  
  Standalone `pdb.agg($1)` binds a parameter. `pdb.agg('...') OVER ()` and `pdb.combine_agg(pdb.agg('...')) OVER ()` inline an escaped JSON literal, support `.filter(where) -> FILTER (WHERE ...) OVER ()`, and accept `AggregateVisibility` (`transaction` | `raw` | `threshold`). Visibility is an argument of `pdb.agg`. `pdb.combine_agg` takes the aggregate JSON. Every `pdb.agg` call in one query uses the same visibility. An omitted argument means `transaction`; mixing omitted and `raw` is a conflict.
- **Index Options — Full `ParadedbIndexOptions` and `pdb.vector(dimensions)`**  
  drizzle-paradedb exposes `search_tokenizer`, `layer_sizes`, `background_layer_sizes`, `mutable_segment_rows`, `training_sample_ratio`, `target_leaf_size`, `partition_by`, `target_segment_count`, and `quantization`. This crate also exposes `replication` and `vector_router_quantization` from the ParadeDB configuration reference. `quantization` is `0` (full-precision only) or an array of **1 to 3 layers**, each layer **1 to 4 bits**. Default is `[1,1]` for vectors of 64 or more dimensions. Native columns use `pdb.vector(N)`; existing pgvector columns keep `vector(N)` and the matching `vector_*_ops` class.
- **Edge-Case Tests**  
  Cover empty term arrays returning 0 rows, `CONCURRENTLY` outside transactions, `pdb.alias` multi-tokenizer fields, synonym `pdb.expand` subqueries, `more_like_this` on the unique key, and strict client-side rejection of invalid modifiers and tokenizer names.
- **EXPLAIN helper**  
  drizzle-paradedb 0.15.0 ships query-plan inspection. This crate ships `diagnostics::explain(db, statement)` so live tests and apps can assert `Custom Scan`, `TopKScanExecState`, and `Scores: true`.

## 3. Crate Naming, Workspace & Version Strategy

### Crate Naming & Targets

- **Primary crate:** `sea-orm-paradedb` (repo: `sea-orm-paradedb`)
- **Core SQL crate:** `sea-query-paradedb` (usable without SeaORM)
- **Optional derive crate:** `sea-orm-paradedb-macros` (behind `macros` feature)
- **Target SeaORM:** `sea-orm` 2.0.x (latest 2.0.4) and `sea-orm-migration` 2.0.x
- **Target SeaQuery:** `sea-query` 1.0.x (latest 1.0.2; uses `Expr` + `ExprTrait`)
- **Target ParadeDB:** PostgreSQL 15–19 · ParadeDB / `pg_search` 0.28.3 (floor 0.28.1)
- **License:** MIT, matching ParadeDB ORMs
- **MSRV:** **1.94.0** (SeaORM 2.0.4). Edition 2024 for every crate. Raise the MSRV only when a language feature in these crates actually requires it.

`sea-orm` 2.0.4 declares MSRV 1.94.0 and `sea-query` 1.0.2 declares MSRV 1.88.0. CI compiles on 1.94 and stable.

### Dependency & Feature Design

These crates select `runtime-tokio` and leave TLS to the application. Workspace `[workspace.dependencies]` lists `sqlx` without a TLS feature.

`sea-query-paradedb` depends on `sea-query` and stays free of `sqlx`, Tokio, and any async runtime.

```toml
[workspace]
members = [
  "crates/sea-query-paradedb",
  "crates/sea-orm-paradedb",
  "crates/sea-orm-paradedb-macros",
]
default-members = [
  "crates/sea-query-paradedb",
  "crates/sea-orm-paradedb",
  "crates/sea-orm-paradedb-macros",
]
resolver = "3"

[workspace.package]
edition = "2024"
rust-version = "1.94"
license = "MIT"

[workspace.dependencies]
sea-query = { version = "1.0", default-features = false, features = [
  "backend-postgres",
  "postgres-array",
  "postgres-range",
  "with-json",
] }
sea-orm = { version = "2.0", default-features = false, features = [
  "sqlx-postgres",
  "runtime-tokio",
  "with-json",
  "postgres-array",
] }
sea-orm-migration = { version = "2.0", default-features = false, features = [
  "sqlx-postgres",
  "runtime-tokio",
] }
sqlx = { version = "0.9", default-features = false, features = [
  "runtime-tokio",
  "postgres",
] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
thiserror = "2"

# crates/sea-orm-paradedb/Cargo.toml
[features]
default = ["migration", "runtime"]
runtime = ["sea-orm/sqlx-postgres", "sea-orm/runtime-tokio"]
migration = ["dep:sea-orm-migration"]
vector = ["sea-query-paradedb/vector", "sea-orm/postgres-vector", "sea-query/postgres-vector"]
macros = ["dep:sea-orm-paradedb-macros"]
```

`sea-orm` with `default-features = false` needs an explicit runtime, `sqlx-postgres`, and `with-json`. `sqlx-postgres` already enables `postgres-array`. `sea-query` needs `with-json` for `pdb.agg`, `postgres-array` for term sets and snippets arrays, and `postgres-range` for `pdb.range` / `pdb.range_term`. The `vector` feature enables SeaORM/`sea-query` `postgres-vector` for pgvector columns and a native `pdb.vector(N)` type in `sea-query-paradedb`. Standalone apps enable a sqlx TLS feature themselves.

Query-only apps can set `default-features = false` and enable `runtime`. Index DDL stays behind `migration`. Vector distances stay behind `vector`.

Publish order: `sea-query-paradedb`, then `sea-orm-paradedb-macros`, then `sea-orm-paradedb`. The macros crate publishes whenever the `macros` feature exists. Path dependencies that `cargo publish` keeps must carry a version:

```toml
sea-query-paradedb = { path = "../sea-query-paradedb", version = "0.1.0" }
sea-orm-paradedb-macros = { path = "../sea-orm-paradedb-macros", version = "0.1.0", optional = true }
```

> **INFO: Why split sea-query-paradedb from sea-orm-paradedb?**
>
> Keeping all SQL AST builders, operators, tokenizers, and index DDL inside `sea-query-paradedb` with zero async runtime lets users of raw `sea-query` + `sqlx` adopt it immediately, makes unit snapshot tests sub-second with `PostgresQueryBuilder`, and keeps `sea-orm-paradedb` a thin facade over `Select<E>`, `ColumnTrait`, `SchemaManager`, and async `diagnostics`.

## 4. Layered Architecture

```mermaid
flowchart LR
  app["SeaORM app"]
  nest["nest-rs-paradedb<br/>separate repo · companion plan"]
  orm["sea-orm-paradedb<br/>ColumnExt · SelectExt · diagnostics · SchemaManagerExt"]
  query["sea-query-paradedb<br/>ParadeDbExpr · search · tokenizer · ParadeDbIndex · Agg"]
  pg["ParadeDB (PG 15–19)<br/>USING paradedb · pdb.* · pg_search 0.28.3"]
  app -->|direct SeaORM| orm
  nest -->|crates.io sea-orm-paradedb| orm
  orm -->|builds Expr / DDL| query
  query -->|SeaQuery 1.0 SQL| pg
```

```text
sea-orm-paradedb/
├── Cargo.toml                         # Workspace root (edition = "2024", core MSRV 1.94)
├── rust-toolchain.toml                # channel = "1.94"
├── README.md                          # Install, MSRV, TLS, examples
├── CHANGELOG.md                       # Workspace summary; crates keep their own CHANGELOG.md
├── release-plz.toml
├── api.json5                          # Copied from rails-paradedb; 10 ops / 29 fns / 19 types
├── deny.toml
├── examples/                          # Runnable mock_items search, facets, vector, hybrid
├── .github/workflows/release-plz.yml
├── crates/
│   ├── sea-query-paradedb/            # Layer 1: pure SQL AST & DDL (zero async runtime, no sqlx)
│   │   ├── CHANGELOG.md
│   │   └── src/
│   │       ├── lib.rs                 # Re-exports: search, indexing, tokenizer, expr, hybrid
│   │       ├── error.rs               # ValidationError for rejected builders
│   │       ├── expr.rs                # ParadeDbExpr: ExprTrait (@@@, |||, &&&, ===, ###, ##, ##>, distances)
│   │       ├── query.rs               # Typed pdb.query RHS wrapper
│   │       ├── search.rs              # pdb.* query builders, modifiers, score, snippets, named_args, expand
│   │       ├── proximity.rs           # ProximityExpr (##, ##>, prox_regex, prox_array, prox_not)
│   │       ├── tokenizer.rs           # 13 tokenizers + token filters + k1/b/pnorms/record/alias
│   │       ├── indexing.rs            # ParadeDbIndexCreateStatement + ALTER INDEX + REINDEX
│   │       ├── agg.rs                 # Typed Agg DSL, AggregateVisibility, .filter(...).over(), combine_agg
│   │       ├── vector.rs              # pdb.vector(N), distance ops, pgvector opclass switch
│   │       ├── synonym.rs             # pdb.expand subquery + synonym table helpers
│   │       ├── join.rs                # Join-pushdown helpers
│   │       └── hybrid.rs              # Reciprocal rank fusion CTE builder
│   ├── sea-orm-paradedb/              # Layer 2: SeaORM 2.0 integration (re-exports Layer 1)
│   │   ├── CHANGELOG.md
│   │   └── src/
│   │       ├── lib.rs                 # Facade: search, indexing, tokenizer, diagnostics, prelude
│   │       ├── select_ext.rs          # ParadeDbSelectExt on sea_orm::Select<E>
│   │       ├── column_ext.rs          # ParadeDbColumnExt on sea_orm::ColumnTrait
│   │       ├── diagnostics.rs         # Async pdb.indexes / schema / verify / vector_* / explain helpers
│   │       ├── migration.rs           # ParadeDbSchemaManagerExt; concurrent path is non-transactional
│   │       └── error.rs               # ValidationError and DbErr wrappers
│   └── sea-orm-paradedb-macros/       # Layer 3 (optional): #[derive(ParadeDbSearchResult)]
│       └── CHANGELOG.md
└── tests/
    ├── snapshots/                     # Pure SQL snapshot tests via PostgresQueryBuilder
    └── integration/                   # Live paradedb/paradedb:0.28.3-pg{15..19}
```

## 5. Idiomatic Rust API Surface

### Public Types Specified Before Coding

These types are part of the 0.1.0 / 0.2.0 public surface. Implement them with the phases that first need them.

| Type | Crate | Role |
| --- | --- | --- |
| `ValidationError` | both SQL and ORM crates | Rejected tokenizer, alias, `k1`/`b`, parse length, snippet/fuzzy, mixed visibility, quantization, `more_like_this` JSON field, score+vector `ORDER BY` |
| `PdbQuery` | `sea-query-paradedb` | Typed RHS for `@@@`: builders, parser text, proximity clauses |
| `ParseOptions` | `sea-query-paradedb` | `lenient` (default false), `conjunction_mode`, max query length 512 |
| `ParadeDbSelectExt` | `sea-orm-paradedb` | Score order, distance order, snippet projection, opt-in `pdb.all()`, Top-K guards |
| `ParadeDbSearchResult` | macros | Derive `FromQueryResult` fields for `score`, `snippet`, `snippets`, `distance` |
| `JoinPushdown` | `sea-query-paradedb` | Records participating tables, indexed join keys, `LIMIT`, and score/distance order |

Builders that can fail validation return `Result<_, ValidationError>`. Infallible column operators such as `pdb_match_any` stay infallible and bind the user string.

### Operators and Vector

| SQL Operator | Semantics | Function / OpClass | Rust API |
| --- | --- | --- | --- |
| `@@@` | General ParadeDB predicate (parser, `pdb.all`, builders) | `pdb.parse(...)` / `pdb.all()` / `PdbQuery` | `col.pdb_search(query)` / `table.pdb_search(query)` |
| `\|\|\|` | Tokenized text match, any token | `pdb.match_disjunction(...)` | `col.pdb_match_any(text)` |
| `&&&` | Tokenized text match, all tokens | `pdb.match_conjunction(...)` | `col.pdb_match_all(text)` |
| `===` | Exact finalized token or token set | `pdb.term(...)` / `pdb.term_set(...)` | `col.pdb_term(tok)` / `col.pdb_term_set(toks)` |
| `###` | Ordered phrase match (optional `::pdb.slop`) | `pdb.phrase(...)` / `pdb.phrase_array(...)` | `col.pdb_phrase(text)` |
| `##` / `##>` | Proximity clause (any order / in order) | `pdb.proximity(...)` / `proximity_in_order(...)` | `prox.within(n, rhs)` / `within_ordered(n, rhs)` |
| `<->` / `<=>` / `<#>` | Vector L2, cosine, and inner-product distance | `pdb.vector_{l2,cosine,ip}_ops` or pgvector `vector_*_ops` | `col.l2_distance(v)` / `cosine_distance(v)` / `inner_product(v)` |

`===` treats the right-hand string as a finalized token. Default tokenizers lowercase, so search for `running`. Index exact original strings with the `literal` tokenizer. A `text[]` right-hand side is a term set. Numeric arrays are not valid `===` right-hand sides; numeric term sets use `pdb.term_set(ARRAY[...])` / `pdb_term_set`. Empty term arrays return 0 rows. `Contains` matches indexed ranges contained by the query range. `Within` matches indexed ranges that contain the query range.

`pdb.all()` and `pdb.parse()` accept either an indexed key column or the table name / alias on the left-hand side of `@@@`. Docs show `mock_items @@@ pdb.all()`. Examples in this plan use `id @@@ pdb.all()` because SeaORM queries already have the entity key. Both shapes are valid.

Vector `ORDER BY` requirements, otherwise ParadeDB falls back to a Postgres sort:

1. The query has a `LIMIT`.
2. Distance is the first `ORDER BY` key, ascending, with `NULLS LAST`, on the indexed column itself.
3. The distance operator matches the index opclass.
4. The query vector is a literal, a bind parameter, or a scalar subquery that does not reference the outer query.
5. Distance on a cast, `1 - distance`, descending distance, or `NULLS FIRST` is unsupported.
6. Mixing `pdb.score()` into a vector `ORDER BY`, or selecting `pdb.score()` beside a vector sort, is unsupported. ParadeDB 0.28.3 falls back to a Postgres sort for that shape.
7. Vector search allows up to four indexed tiebreakers after the distance.
8. A distance predicate in `WHERE` is not pushed into the index. Take Top-K first, then filter `distance < threshold` in an outer query.

Unfiltered nearest neighbors have two documented shapes. [Querying Vectors](https://www.paradedb.com/docs/reference/vector/querying) shows `ORDER BY distance ASC NULLS LAST, id LIMIT k` with no `WHERE`. The [Operator Reference](https://www.paradedb.com/docs/reference/operators-and-functions) says vector search also contains a ParadeDB predicate such as `id @@@ pdb.all()`. Live `EXPLAIN` tests cover both shapes and record which one 0.28.3 accelerates. Hybrid RRF and scalar-only aggregate queries use `id @@@ pdb.all()`. Hybrid ranking uses reciprocal rank fusion.

`pdb.alias` is a **column cast**, not a right-hand modifier. Index an extra tokenizer with `alias=description_simple`, then query `description::pdb.alias('description_simple') ||| $1`. Prefer leaving a `literal` tokenizer un-aliased so `ORDER BY`, `GROUP BY`, and aggregates can name the column directly. Alias names are quoted identifiers after an allowlist check (`[A-Za-z_][A-Za-z0-9_]*`).

### `ParadeDbSelectExt`

```rust
pub trait ParadeDbSelectExt<E: EntityTrait>: Sized {
    fn pdb_all(self, key: E::Column) -> Self;
    fn pdb_order_by_score_desc(self, key: E::Column) -> Self;
    fn pdb_order_by_distance(self, distance: Expr, tiebreak: E::Column) -> Result<Self, ValidationError>;
    fn pdb_snippet(self, col: E::Column, opts: SnippetOptions) -> Result<Self, ValidationError>;
    fn pdb_require_limit(self) -> Result<Self, ValidationError>;
}
```

- `pdb_all` is opt-in. Ordinary SeaORM `count` / `sum` / `group_by` keep their current SQL. Callers who want aggregate or Top-K pushdown add `.pdb_all(Entity::Id)`.
- `pdb_order_by_score_desc` emits `ORDER BY pdb.score(key) DESC` and expects a following indexed tiebreaker.
- `pdb_order_by_distance` emits ascending distance with `NULLS LAST`, then the tiebreaker. It rejects a query that already selects or orders by `pdb.score()`.
- `pdb_snippet` requires a later `.limit(...)`. `pdb_require_limit` fails when a snippet, score Top-K, or vector Top-K query has no `LIMIT`.
- Score and snippet helpers require a ParadeDB operator already present on the same table, or a preceding `.pdb_all(key)`.

### Builders and Modifiers

| ParadeDB SQL | Purpose | Rust API (`sea_orm_paradedb::search`) |
| --- | --- | --- |
| `PdbQuery` | Typed right-hand side of `@@@`: builders, parser text, proximity clauses | `search::query(...)` / `PdbQuery` |
| `pdb.all()` | Match every indexed row; required to push aggregates that have no other ParadeDB operator | `search::all()` |
| `pdb.empty()` | Match no rows | `search::empty()` |
| `pdb.parse(query, ...)` | Query-parser expression with `lenient` / `conjunction_mode` | `search::parse(q, ParseOptions)` |
| `pdb.parse_with_field(...)` | Parse relative to the left-hand field | `search::parse_with_field(q, opts)` |
| `pdb.match(...)` | Tokenized match with tokenizer, fuzzy, prefix, conjunction | `search::match_query(value, MatchOptions)` |
| `pdb.match_disjunction(...)` / `pdb.match_conjunction(...)` | Function forms of `\|\|\|` and `&&&` | `search::match_disjunction(...)` / `search::match_conjunction(...)` |
| `pdb.term(...)` | Function form of `===` | `search::term(value)` |
| `pdb.phrase(...)` | Function form of `###` | `search::phrase(value, slop)` |
| `pdb.regex` / `pdb.regex_phrase` | Regex token and regex phrase matching | `search::regex(pat)` / `search::regex_phrase(pats, opts)` |
| `pdb.phrase_prefix(terms)` | Prefix-aware phrase autocomplete | `search::phrase_prefix(terms, max_expansion)` |
| `pdb.phrase_array(terms)` | Pretokenized phrase match | `search::phrase_array(terms)` |
| `pdb.range(range)` | Match values inside a Postgres range | `search::range(BoundRange)` / `search::range_bound(BoundRange)` |
| `pdb.range_term(value)` | Range field contains a term | `search::range_term_value(value)` |
| `pdb.range_term(range, rel)` | Range term with relation (`Intersects`, `Contains`, `Within`) | `search::range_term(BoundRange, RangeTermRelation)` |
| `pdb.term_set(values)` | Match any value from an array | `search::term_set(values)` |
| `pdb.fuzzy_term(...)` | Fuzzy exact-token query | `search::fuzzy_term(value, opts)` |
| `id @@@ pdb.more_like_this(id \| json, ...)` | Document similarity. Left-hand side is the unique key column | `key.pdb_more_like_this_id(id, opts)` / `key.pdb_more_like_this_doc(doc, opts)` |
| `pdb.exists()` | Field existence check | `search::exists()` |
| `pdb.expand(query, rule)` | Synonym expansion; used as a subquery on the match/phrase/parser RHS | `search::expand_subquery(query, rule_column, table)` |
| `::pdb.fuzzy` / `::pdb.boost` / `::pdb.const` / `::pdb.slop` | Typed casts on right-hand expressions | `.fuzzy(dist)` / `.boost(f32)` / `.const_score(f32)` / `.slop(u32)` |
| `col::pdb.alias(name)` | Query an aliased indexed field | `search::alias(col, name)` |

`pdb.parse` is Tantivy query syntax for untrusted user strings. Bind the query text. Default to strict parsing. Cap length at 512 characters. `lenient => true` is opt-in. Token-match helpers (`pdb_match_any`, `pdb_term`) stay the default for ordinary search boxes.

`more_like_this` SQL shape:

```sql
WHERE id @@@ pdb.more_like_this(3)
WHERE id @@@ pdb.more_like_this(3, ARRAY['description'])
WHERE id @@@ pdb.more_like_this('{"description": "Sleek running shoes", "category": "footwear"}')
WHERE id @@@ pdb.more_like_this(
    3,
    fields => ARRAY['description'],
    min_term_frequency => 1,
    min_doc_frequency => 1,
    max_doc_frequency => 1000,
    max_query_terms => 25,
    min_word_length => 3,
    max_word_length => 40,
    stopwords => ARRAY['the', 'a']
)
```

The left-hand side of `@@@` is a unique key field. If that field is not unique, ParadeDB uses the first matching document as the reference. JSON fields are ignored by default; naming a JSON field in `fields` errors. Default `max_query_terms` is 25. `MoreLikeThisOptions` exposes `fields`, `min_term_frequency`, `min_doc_frequency`, `max_doc_frequency`, `max_query_terms`, `min_word_length`, `max_word_length`, and `stopwords`.

Synonym SQL shape:

```sql
CREATE TABLE shop_synonyms (id serial PRIMARY KEY, rule pdb.synonym_rule NOT NULL);
INSERT INTO shop_synonyms (rule) VALUES
    ('couch, sofa, divan'),
    ('sneakers => running shoes');
-- Official quickstart index. A scored search table still needs a key field.
CREATE INDEX shop_synonyms_idx ON shop_synonyms
USING paradedb (rule);
-- Match the searched field tokenizer when description uses pdb.simple('stemmer=english'):
CREATE INDEX shop_synonyms_en_idx ON shop_synonyms
USING paradedb ((rule::pdb.simple('stemmer=english')));

WHERE description ||| (SELECT pdb.expand($1, rule) FROM shop_synonyms)
```

`pdb.expand` takes the query string and the synonym-rule column. `synonym::create_table` / `synonym::create_index` emit that DDL. Rules use `pdb.synonym_rule` and Apache Solr syntax: comma lists are equivalence rules, `=>` is directed, multi-word terms match as phrases, and invalid syntax fails on `INSERT`. The synonym index must use the same tokenizer as the searched field; one table can hold one index per tokenizer. Supported query types are match conjunction, match disjunction, phrase, fuzzy, and the query parser. Tune `paradedb.synonyms_max_alternatives` (default 32) and `paradedb.synonyms_max_rules_per_key` (default 1024).

Proximity builders: `pdb.prox_term`, `pdb.prox_regex`, `pdb.prox_array`, `pdb.prox_clause`, `pdb.prox_clause_in_order`, `pdb.prox_not`, `pdb.proximity`, `pdb.proximity_in_order`.

### Scoring, Snippets and Aggregations

| ParadeDB SQL | Purpose | Rust API |
| --- | --- | --- |
| `pdb.score(col)` | BM25 relevance score (`float4`) | `search::score(Entity::Id)` |
| `pdb.explain_score(col)` | BM25 breakdown as `jsonb`; SELECT list only | `search::explain_score(Entity::Id)` |
| `pdb.snippet(col, ...)` | Single best highlighted snippet; quote `"limit"` / `"offset"` | `search::snippet(col, SnippetOptions)` |
| `pdb.snippets(col, ...)` | Snippet array; quote `"limit"` / `"offset"`; `sort_by` is `score` or `position` | `search::snippets(col, SnippetsOptions)` |
| `pdb.snippet_positions(col)` | Byte offsets `[start, end)`; quote `"limit"` / `"offset"` | `search::snippet_positions(col, opts)` |
| `pdb.agg(json, visibility?)` | Elasticsearch-compatible JSON aggregation | `search::agg(Agg::terms(...), visibility)` |
| `pdb.agg(json) [FILTER (WHERE ...)] OVER ()` | Top-K + facet window; inlines JSON literal | `search::agg(spec).filter(cond).over()` |
| `pdb.combine_agg(pdb.agg(json)) OVER ()` | Cross-group facet in `GROUP BY` queries (0.26.2+) | `search::combine_agg(agg).over()` |

Score and snippet functions require a ParadeDB operator on the same table. Highlighting is expensive: snippet queries require `LIMIT`. Highlighting is unsupported for fuzzy search; the snippet builder rejects that combination. `pdb.explain_score` is for query tuning; its JSON keys can change between releases. Bind `start_tag` and `end_tag` as parameters in the SQL crates. ParadeDB accepts arbitrary tags.

**BM25 scores and row visibility.** ParadeDB computes BM25 statistics over every indexed row, including rows a row-level security policy or application Ability hides. A score returned to a restricted caller can depend on rows that caller cannot read. Return scores only when the index is private to that caller, keep restricted rows in a separate table and index, or omit scores from the response. Dead rows stay in those statistics until `VACUUM`.

ParadeDB also pushes native SQL aggregates into the index when the query contains a ParadeDB predicate and the aggregate fields are indexed: `COUNT`, `SUM`, `AVG`, `MIN`, `MAX`, `STDDEV`, `VARIANCE`, `BOOL_AND`, `BOOL_OR`, `ARRAY_AGG`, `STRING_AGG`, `GROUP BY`, `HAVING`, and per-aggregate `FILTER`. Scalar-only aggregate queries add `id @@@ pdb.all()` through the opt-in `.pdb_all(key)` helper. `SelectExt` keeps ordinary SeaORM aggregate methods unchanged until the caller asks for pushdown.

Top-K rules:

1. The query has a `LIMIT`.
2. A ParadeDB operator is present at the same query level as `ORDER BY ... LIMIT`.
3. Every `ORDER BY` column is indexed. Text sort keys use the `literal` or `literal_normalized` tokenizer and a byte-ordered collation (`C` / `POSIX`, their `.UTF-8` variants, or the `builtin` provider on PostgreSQL 17+). Add `COLLATE "C"` when the database default is not byte-ordered.
4. Indexed `lower(col)` is a supported text sort when `lower(col)` is indexed with `literal` or `literal_normalized`.
5. A Postgres range column receives Top-K only as the **leading** `ORDER BY` key.
6. Direct `ORDER BY` on a JSON subfield is unsupported. Project the value, index it with `pdb.alias`, and order by that expression.
7. Score and distance sorts add an indexed tiebreaker such as `id`. Prefer an integer tiebreaker.
8. Field Top-K currently pushes down at most **3** `ORDER BY` columns. Vector search allows distance plus up to **4** tiebreakers.
9. Deep `OFFSET` with Top-K often becomes `LIMIT n+offset`. Cap offset in public search APIs. Search pages document offset because BM25 order is not the primary key.

Facet rules:

- Window facets require `pdb.agg(...) OVER ()`.
- Aggregate pushdown requires a ParadeDB predicate. Scalar-only filters add `id @@@ pdb.all()` through `.pdb_all(key)`.
- `pdb.combine_agg` wraps `pdb.agg(...)`. Grouped `combine_agg` does not support `filter` JSON aggregates; use `value_count` on a non-null scalar field for a grouped total. `{"filter": "*"}` is the cheap row count.
- Inline and escape JSON literals in `OVER ()` clauses. Bind JSON only for standalone `pdb.agg($1)`.
- Every `pdb.agg` in one query uses the same `visibility`.
- Terms, Top-K text sorts, and aggregates on text or JSON fields require the `literal` or `literal_normalized` tokenizer.
- JSON keys used in `pdb.agg` need the JSON document indexed with `columnar=true` and field names such as `metadata.color`. A `metadata->>'color'` sub-path indexed with an alias is aggregated by that alias (`metadata_color`), not by `metadata.color`. `expand_dots` controls whether JSON sub-paths become dotted field names.

Typed `Agg` builders: `filter_all`, `terms`, `range`, `histogram`, `date_histogram`, `avg`, `sum`, `min`, `max`, `count`, `stats`, `percentiles`, `cardinality`, `top_hits`, nested sub-aggs, plus `Agg::raw(serde_json::Value)`.

### Hybrid Search

Hybrid search fuses a BM25 Top-K branch and a vector Top-K branch with reciprocal rank fusion:

```text
weight / (k + rank)
```

Default `k = 60`. Fetch 100–200 candidates per branch for a top-10 result. Both branches use the same eligibility filters. Each branch orders by its own key plus an indexed tiebreaker. The vector branch uses `id @@@ pdb.all()` when it has no other ParadeDB predicate. `hybrid::rrf(...)` emits the CTE/`RANK()` shape from the ParadeDB hybrid docs:

```sql
WITH text AS (
    SELECT id, RANK() OVER (ORDER BY pdb.score(id) DESC, id) AS rank
    FROM mock_items
    WHERE description ||| $1
    ORDER BY pdb.score(id) DESC, id
    LIMIT 20
),
vector AS (
    SELECT id, RANK() OVER (ORDER BY embedding <=> $2, id) AS rank
    FROM mock_items
    WHERE id @@@ pdb.all()
    ORDER BY embedding <=> $2 ASC NULLS LAST, id
    LIMIT 20
),
fused AS (
    SELECT id, sum(weight) AS score
    FROM (
        SELECT id, 1.0 / (60 + rank) AS weight FROM text
        UNION ALL
        SELECT id, 0.7 / (60 + rank) AS weight FROM vector
    ) u
    GROUP BY id
)
SELECT m.id, m.description, f.score
FROM fused f
JOIN mock_items m USING (id)
ORDER BY f.score DESC, m.id
LIMIT 5;
```

`EXPLAIN` on each branch must show `TopKScanExecState`. Equal weights (`1.0` / `1.0`) are the starting point; tune `k` and weights against a labelled query set.

### Joins

Join pushdown applies when every participating table has a ParadeDB index, the query has a ParadeDB operator or vector `ORDER BY`, join/filter/`ORDER BY` columns are indexed (text and JSON fields must be `columnar`), and row-returning joins include `LIMIT`. Score-ordered joins may combine per-table `pdb.score(...)` with `+`, `*`, and positive constants. Live tests require `Custom Scan (ParadeDB Join Scan)`. A failed pushdown falls back to Postgres and emits a `paradedb.planner_warnings` warning.

`JoinPushdown` helpers in 0.2.0:

- `join::require_limit(select)` rejects a row-returning join with no `LIMIT`.
- `join::score_sum(left_key, right_key)` emits `pdb.score(left) + pdb.score(right)`.
- `join::score_weighted(key, weight)` emits `weight * pdb.score(key)` for a positive constant.
- Outer-join score sums wrap unmatched sides in `COALESCE(pdb.score(...), 0)`.
- Vector `ORDER BY` on a join stays ascending and uses tiebreakers from the same table as the vector column.

### Tokenizers, Filters and Field Options

Support all 13 tokenizers: `UnicodeWords`, `Simple`, `Icu`, `ChineseCompatible`, `Jieba`, `Lindera`, `Literal`, `LiteralNormalized`, `Ngram`, `EdgeNgram`, `RegexPattern`, `SourceCode`, `Whitespace`. The default text tokenizer is `unicode_words`.

Token filters (every tokenizer except `literal`): `lowercase`, `stemmer`, `ascii_folding`, `stopwords`, `alphanumeric_only`, `token_length`, `trim`. `literal` rejects token filters. `literal_normalized` accepts them.

Per-field options: `k1` in `0.0..=100.0` (default 1.2), `b` in `0.0..=1.0` (default 0.75), `pnorms` (default false; enable on BM25 Top-K text fields), `bitmap_postings` (default true), `record` (`position` | `freq` | `basic`), `columnar`, `alias`, `expand_dots`. Validate ngram / edge-ngram bounds. `record` defaults to `position`, except `literal` tokenizers, which default to `basic`. `record=freq` or `record=basic` makes phrase and proximity queries error. `columnar` defaults to false except for `literal` and `literal_normalized`. Enable `columnar=true` on text or JSON fields used in joins, facets, or aggregates.

Index `text[]` / `varchar[]` columns as array fields. Index JSON/JSONB as a whole document or as `jsonb ->> key` sub-paths. Postgres allows 32 index columns; wider tables wrap extra fields in `ROW(...)::composite_type`.

### Diagnostics

| ParadeDB SQL | Purpose | Async Helper |
| --- | --- | --- |
| `pdb.indexes()` | List ParadeDB indexes | `diagnostics::indexes(db).await?` |
| `pdb.schema(idx)` / `pdb.index_fields(idx)` | Field types and tokenizer settings | `diagnostics::schema(db, idx).await?` / `diagnostics::index_fields(...)` |
| `pdb.index_segments(idx)` | Segment counts, docs, sizes | `diagnostics::index_segments(db, idx).await?` |
| `pdb.index_info(idx)` | Per-segment visibility and size | `diagnostics::index_info(db, idx).await?` |
| `pdb.index_created_at(idx)` / `pdb.index_created_by(idx)` | Creation time and `pg_search` version | `diagnostics::index_created_at(...)` / `diagnostics::index_created_by(...)` |
| `pdb.version_info()` | Installed `pg_search` version | `diagnostics::version_info(&conn).await?` |
| `pdb.verify_index(idx, ...)` | Integrity check for one index | `diagnostics::verify_index(db, idx, opts).await?` |
| `pdb.verify_all_indexes(...)` | Integrity check across indexes | `diagnostics::verify_all_indexes(db, opts).await?` |
| `pdb.synonym_expansion(synonym_idx, q)` | Debug synonym expansion | `diagnostics::synonym_expansion(db, synonym_idx, q).await?` |
| `pdb.vector_info(idx, field)` | Per-segment vector stats | `diagnostics::vector_info(db, idx, field).await?` |
| `pdb.vector_config(idx, field)` | Quantization the index builds with | `diagnostics::vector_config(db, idx, field).await?` |
| `pdb.vector_clusters(idx, field)` | IVF cluster sizes | `diagnostics::vector_clusters(db, idx, field).await?` |
| `pdb.vector_estimator_info(idx, field, queries?)` | Quantized distance estimator error | `diagnostics::vector_estimator_info(...)` |
| `pdb.vector_dims(pdb.vector)` | Dimension count of a `pdb.vector` value | `diagnostics::vector_dims(...)` |
| `pdb.merge_info` / `pdb.vacuum_info` | Merge and vacuum queues | `diagnostics::merge_info` / `vacuum_info` |
| `pdb.layer_sizes` / `pdb.background_layer_sizes` / `pdb.combined_layer_sizes` | Merge layer thresholds | `diagnostics::layer_sizes` / `background_layer_sizes` / `combined_layer_sizes` |
| `pdb.storage_info` / `pdb.page_info` / `pdb.find_ctid` | Low-level metadata pages and heap tuple lookup | `diagnostics::storage_info` / `page_info` / `find_ctid` |
| `pdb.merge_lock_garbage_collect(idx)` | Clear stale merge-lock entries | `diagnostics::merge_lock_garbage_collect(db, idx).await?` |
| `EXPLAIN` | Pushdown inspection | `diagnostics::explain(db, statement).await?` |

Readiness probes call `pdb.version_info()`. `pdb.indexes()` and other metadata functions require `pg_stat_scan_tables` (inherited by `pg_monitor`). Ordinary app roles often lack that grant. `pdb.verify_index` is an operator integrity scan. `pdb.merge_lock_garbage_collect` requires table `MAINTAIN` on PostgreSQL 17+ (including `pg_maintain`) or table ownership on older versions. Related view: `pdb.index_layer_info`. Diagnostics helpers take `&impl ConnectionTrait`.

### Implementation Rules

- Mirror SeaQuery 1.0's `extension::postgres::PgExpr: ExprTrait` pattern: define `ParadeDbExpr: ExprTrait` for any `Expr` and blanket-implement `ParadeDbColumnExt` for all `sea_orm::ColumnTrait` types.
- Bind user search strings, regexes, arrays, JSON documents, vectors, and snippet tags via SeaQuery `Expr::val(...)` (`$1`, `$2`). Tokenizer names, operator classes, `sort_by`, visibility, and validated numeric options (`k1`, `b`, `slop`, `distance`) render as SQL literals after allowlist checks. Alias names render as quoted identifiers after the identifier allowlist.
- Escape JSON string literals used in window `pdb.agg('...')`.
- Reject unknown tokenizer names and invalid `k1`/`b` in the SQL crates. Return `ValidationError`; do not panic on user input.
- Quote `"limit"` and `"offset"` on `pdb.snippet`, `pdb.snippets`, and `pdb.snippet_positions`.
- `more_like_this` helpers take the unique key column as the left-hand side of `@@@`.
- Snippet builders reject fuzzy queries and queries that have no `LIMIT` once they are attached to a `Select`.
- `.pdb_all(key)` is explicit. Helpers never rewrite an ordinary SeaORM aggregate behind the caller's back.

## 6. SeaQuery 1.0 DDL Gap and Migration Builder

> **WARNING: Critical finding from sea-query 1.0.2 source inspection**
>
> `sea_query::IndexCreateStatement` supports `IndexType::Custom("paradedb")`, expression columns (`IndexColumn::Expr`), operator classes, `CONCURRENTLY`, `IF NOT EXISTS`, and `WHERE` partial filters. Postgres rendering in `src/backend/postgres/index.rs` has no `WITH (...)` storage-parameter clause. ParadeDB `WITH (partition_by = '...', target_segment_count = 16, search_tokenizer = '...', quantization = ...)` needs a dedicated builder.

- **DDL Builder — `ParadeDbIndexCreateStatement` in `sea-query-paradedb`**  
  Renders `CREATE INDEX [CONCURRENTLY] [IF NOT EXISTS] name ON table USING paradedb (fields...) [WITH (...)] [WHERE ...]`, quoting identifiers through `PostgresQueryBuilder`. Also emit `DROP INDEX [CONCURRENTLY] [IF EXISTS]`, `ALTER INDEX ... SET (...)`, `REINDEX INDEX`, and `REINDEX INDEX CONCURRENTLY`.
- **Extension bootstrap**  
  The first ParadeDB migration emits `CREATE EXTENSION IF NOT EXISTS pg_search`. Self-hosted installs also need `pg_search` in `shared_preload_libraries` before that statement succeeds. See [Operations Notes](#10-operations-notes).
- **Key field**  
  Search indexes that call `pdb.score()` include a unique key column, typically the primary key, matching ParadeDB create-index examples. Synonym indexes follow the official synonym DDL and may be `USING paradedb (rule)` or a tokenizer cast of `rule`.
- **Field Types — `ParadeDbField`, `VectorField`, JSON, arrays, expressions, composites**  
  Plain columns, tokenizer casts (`(col::pdb.simple('stemmer=english'))`), JSON documents (`(metadata::pdb.unicode_words('columnar=true'))`), JSON sub-paths (`((meta->>'color')::pdb.ngram(2, 3))` for search, or a columnar literal projection for facets), `text[]` arrays, aliased extra tokenizers, `lower(col)` literal expressions, `ROW(...)::composite` for 32+ columns, and vector opclasses (`embedding pdb.vector_cosine_ops` or pgvector `vector_cosine_ops`).
- **`WITH (...)` options**  
  Search: `partition_by`, `target_segment_count`, `search_tokenizer`, `training_sample_ratio`, `target_leaf_size`, `quantization` (`0` or 1–3 layers of 1–4 bits), `vector_router_quantization`, `replication` (`1` or `2`). Write: `layer_sizes`, `background_layer_sizes`, `mutable_segment_rows`.
- **Vector index constraints**  
  One vector column per ParadeDB index. Dimensions are required (`pdb.vector(N)`, 1 to 16,000). An index with a vector field partitions by that field unless `partition_by = ''`. Any other `partition_by` needs `SET paradedb.vector_allow_scalar_partition = on` at build time. Recall holds for queries that filter to one partition and drops for queries that span partitions.
- **Partial indexes**  
  ParadeDB uses a partial index only when the query repeats the same `WHERE` predicate. Builders that create `WHERE deleted_at IS NULL` also expose that predicate so query helpers can AND it in.
- **Covering index**  
  A ParadeDB index stores every indexed column. Adding, removing, or retokenizing a field requires a rebuild. Use the concurrent v2 path below.
- **Migration Trait — `ParadeDbSchemaManagerExt`**  
  `manager.create_paradedb_index(idx).await?` and `manager.drop_paradedb_index(name, if_exists).await?` run a `DbBackend::Postgres` statement. `create_paradedb_index_concurrently` and `reindex_concurrently` require a connection outside a transaction. SeaORM 2.0.4 migrations wrap `up()` in a transaction by default. A concurrent migration sets `fn use_transaction(&self) -> Option<bool> { Some(false) }`, keeps the session open for the whole build, and still refuses `CONCURRENTLY` when the connection is inside a transaction. Operator helpers remain available for builds that run outside the migrator. Import `SchemaManager`, `MigrationTrait`, `DbErr`, and `Expr` from `sea_orm_migration::prelude`.
- **Zero-downtime schema change**  
  Build `search_idx_v2` concurrently, confirm `pg_index.indisvalid`, `indisready`, and `indislive` are all true, then drop the old index. Track progress with `pg_stat_progress_create_index`. If `CREATE INDEX CONCURRENTLY` or `REINDEX CONCURRENTLY` is cancelled, drop the leftover `INVALID` index before retrying.
- **SeaORM 1.x**  
  SeaORM 1.1 depends on sea-query 0.32 (`SimpleExpr`). Main targets SeaORM 2.0 / SeaQuery 1.0. Maintain a 0.x backport only if downstream demand requires SeaORM 1.1.

## 7. Reference Rust Examples

### Migration and Index

```rust
use sea_orm_migration::prelude::*;
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex, VectorField, VectorMetric};
use sea_orm_paradedb::migration::ParadeDbSchemaManagerExt;
use sea_orm_paradedb::tokenizer::{LiteralOptions, SimpleOptions, Tokenizer, UnicodeWordsOptions};

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .get_connection()
            .execute_unprepared("CREATE EXTENSION IF NOT EXISTS pg_search")
            .await?;

        let idx = ParadeDbIndex::create("search_idx")
            .on(MockItems::Table)
            .if_not_exists()
            .key(MockItems::Id)
            .field(
                ParadeDbField::col(MockItems::Description).with_tokenizer(
                    Tokenizer::simple(
                        SimpleOptions::default()
                            .stemmer("english")
                            .k1(0.9)
                            .b(0.3)
                            .pnorms(true),
                    ),
                ),
            )
            .field(
                ParadeDbField::col(MockItems::Description).with_tokenizer(
                    Tokenizer::simple(SimpleOptions::default().alias("description_simple")),
                ),
            )
            .field(
                ParadeDbField::col(MockItems::Category).with_tokenizer(
                    Tokenizer::literal(LiteralOptions::default()),
                ),
            )
            .field(ParadeDbField::col(MockItems::Rating))
            .field(
                ParadeDbField::col(MockItems::Metadata).with_tokenizer(
                    Tokenizer::unicode_words(UnicodeWordsOptions::default().columnar(true)),
                ),
            )
            .field(
                ParadeDbField::json_text(MockItems::Metadata, "color")
                    .with_tokenizer(Tokenizer::ngram(2, 3)),
            )
            .field(
                ParadeDbField::json_text(MockItems::Metadata, "color")
                    .with_tokenizer(
                        Tokenizer::literal(LiteralOptions::default().alias("metadata_color")),
                    ),
            )
            .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
            .target_segment_count(16);

        // Vector indexes partition by the vector field unless partition_by is ''.
        // Tenant/rating partition_by on a vector index needs
        // SET paradedb.vector_allow_scalar_partition = on at build time.
        manager.create_paradedb_index(idx).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.drop_paradedb_index("search_idx", true).await
    }
}
```

`description` enables `pnorms=true` because the BM25 example orders by score. `category` uses `literal` so `pdb_term` and `Agg::terms("category")` see a finalized token. `metadata` is indexed as a columnar JSON document so `Agg::terms("metadata.color")` can read `metadata.color`. JSON `color` is also indexed twice as a sub-path: ngram for search, aliased literal `metadata_color` for a sub-path facet. `SchemaManager` comes from `sea_orm_migration::prelude`.

A concurrent rebuild migration adds:

```rust
fn use_transaction(&self) -> Option<bool> {
    Some(false)
}
```

and calls `manager.create_paradedb_index_concurrently(idx_v2).await?`.

### BM25 and Snippet

```rust
use sea_orm::{
    ColumnTrait, DatabaseConnection, EntityTrait, FromQueryResult, QueryFilter, QueryOrder,
    QuerySelect,
};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search::{self, SnippetOptions};

#[derive(Debug, FromQueryResult)]
pub struct SearchHit {
    pub id: i32,
    pub description: String,
    pub rating: i32,
    pub score: f32,
    pub snippet: Option<String>,
}

pub async fn search_items(
    db: &DatabaseConnection,
    term: &str,
    min_rating: i32,
) -> Result<Vec<SearchHit>, sea_orm::DbErr> {
    let score_expr = search::score(mock_items::Column::Id);
    let snippet_expr = search::snippet(
        mock_items::Column::Description,
        SnippetOptions::default()
            .start_tag("<mark>")
            .end_tag("</mark>")
            .max_num_chars(120),
    )?;

    mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .column(mock_items::Column::Rating)
        .expr_as(score_expr.clone(), "score")
        .expr_as(snippet_expr, "snippet")
        .filter(
            mock_items::Column::Description
                .pdb_match_any(term)
                .and(mock_items::Column::Rating.gte(min_rating)),
        )
        .order_by_desc(score_expr)
        .order_by_asc(mock_items::Column::Id)
        .limit(10)
        .into_model::<SearchHit>()
        .all(db)
        .await
}
```

Return `score` only when the caller may see corpus statistics for every indexed row. Tenant-restricted APIs omit the field.

### Faceted Window Agg

```rust
use sea_orm::{
    DatabaseConnection, EntityTrait, FromQueryResult, QueryFilter, QueryOrder, QuerySelect,
};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search::{self, Agg, AggregateVisibility};
use serde_json::Value;

#[derive(Debug, FromQueryResult)]
pub struct FacetedHit {
    pub id: i32,
    pub description: String,
    pub rating: i32,
    pub total_count: Value,
    pub category_facets: Value,
    pub color_facets: Value,
}

pub async fn top_k_with_facets(
    db: &DatabaseConnection,
    category: &str,
) -> Result<Vec<FacetedHit>, sea_orm::DbErr> {
    let visibility = AggregateVisibility::Transaction;
    let count_facet = search::agg(Agg::filter_all(), visibility).over();
    let terms_facet = search::agg(Agg::terms("category").size(10), visibility).over();
    let color_facet = search::agg(Agg::terms("metadata.color").size(10), visibility).over();

    mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .column(mock_items::Column::Rating)
        .expr_as(count_facet, "total_count")
        .expr_as(terms_facet, "category_facets")
        .expr_as(color_facet, "color_facets")
        .filter(mock_items::Column::Category.pdb_term(category))
        .order_by_desc(mock_items::Column::Rating)
        .order_by_asc(mock_items::Column::Id)
        .limit(10)
        .into_model::<FacetedHit>()
        .all(db)
        .await
}
```

`metadata.color` matches the columnar JSON document field. A facet over the aliased sub-path uses `metadata_color`.

### Filtered Vector ANN

```rust
use sea_orm::{
    sea_query::NullOrdering, DatabaseConnection, EntityTrait, FromQueryResult, QueryFilter,
    QueryOrder, QuerySelect,
};
use sea_orm_paradedb::prelude::*;

#[derive(Debug, FromQueryResult)]
pub struct VectorHit {
    pub id: i32,
    pub description: String,
    pub distance: f64,
}

pub async fn filtered_vector_search(
    db: &DatabaseConnection,
    query_vec: Vec<f32>,
    category: &str,
) -> Result<Vec<VectorHit>, sea_orm::DbErr> {
    let dist = mock_items::Column::Embedding.cosine_distance(query_vec);

    mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .expr_as(dist.clone(), "distance")
        .filter(mock_items::Column::Category.pdb_term(category))
        .order_by_with_nulls(dist, sea_orm::Order::Asc, NullOrdering::Last)
        .order_by_asc(mock_items::Column::Id)
        .limit(10)
        .into_model::<VectorHit>()
        .all(db)
        .await
}
```

Unfiltered nearest neighbors have two shapes. Shape A omits `WHERE` and still `ORDER BY distance ASC NULLS LAST, id LIMIT k`. Shape B adds `id @@@ pdb.all()`. Live `EXPLAIN` tests run both and record which one 0.28.3 accelerates. Use `.pdb_all(id)` on the vector branch of hybrid RRF, and on aggregate queries that otherwise have only scalar filters. Keep distance thresholds in an outer query after Top-K.

### More Like This

```rust
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search::MoreLikeThisOptions;

let cond = mock_items::Column::Id.pdb_more_like_this_id(
    3,
    MoreLikeThisOptions::default().fields(["description"]),
);

let _ = mock_items::Entity::find()
    .filter(cond)
    .order_by_asc(mock_items::Column::Id);
```

The predicate is `id @@@ pdb.more_like_this(...)`. JSON field names in `fields` are rejected before SQL is rendered.

### Synonym Match

```rust
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryTrait};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search;

// SELECT pdb.expand($1, "rule") FROM "shop_synonyms"
let expanded = search::expand_subquery(term, shop_synonyms::Column::Rule, shop_synonyms::Entity)?;
let cond = mock_items::Column::Description.pdb_match_any(expanded);

let _ = mock_items::Entity::find().filter(cond);
```

`search::expand_subquery` returns a `PdbQuery` wrapping the SeaQuery subquery and rejects an empty query string. Pass it to `pdb_match_any`, `pdb_phrase`, or `pdb_search`. It does not call `.from()` on the expand builder.

### Hybrid Reciprocal Rank Fusion

```rust
use sea_orm_paradedb::hybrid::{self, RrfBranch};
use sea_orm_paradedb::search;

let fused = hybrid::rrf()
    .k(60)
    .text(
        RrfBranch::bm25()
            .match_any(mock_items::Column::Description, term)
            .tiebreak(mock_items::Column::Id)
            .limit(100)
            .weight(1.0),
    )
    .vector(
        RrfBranch::cosine(mock_items::Column::Embedding, query_vec)
            .filter(mock_items::Column::Id.pdb_search(search::all()))
            .tiebreak(mock_items::Column::Id)
            .limit(100)
            .weight(0.7),
    )
    .limit(10);
```

Both branches share eligibility filters. The vector branch uses `id @@@ pdb.all()` when it has no other ParadeDB predicate. Each branch orders by its own key plus `id`.

### Opt-in Aggregate Pushdown

```rust
use sea_orm::{EntityTrait, PaginatorTrait, QueryFilter};
use sea_orm_paradedb::prelude::*;

let count = mock_items::Entity::find()
    .filter(mock_items::Column::Rating.gte(4))
    .pdb_all(mock_items::Column::Id)
    .count(db)
    .await?;
```

Without `.pdb_all(...)`, SeaORM emits ordinary `COUNT(*)` SQL.

## 8. Testing, CI and Parity Governance

### Verification Strategy

- **Tier 1 — SQL Snapshot Tests** (`insta` + `PostgresQueryBuilder`): exact SQL and bound `$1..$n` vectors for every operator, modifier, tokenizer, proximity tree, `pdb.agg` window, synonym subquery, `more_like_this` key predicate, hybrid CTE, and `CREATE INDEX USING paradedb` statement.
- **Tier 2 — Live ParadeDB Integration Tests**: `paradedb/paradedb:0.28.3-pg17` via `testcontainers-modules` locally and GitHub Actions service containers in CI. Setup runs `CREATE EXTENSION IF NOT EXISTS pg_search` and seeds `mock_items` with `CALL pdb.create_paradedb_test_table(table_name => 'mock_items', schema_name => 'public')`. Mirror drizzle-paradedb `mock_items` across indexing, query, facets, vector, hybrid, synonyms, joins, and diagnostics.
- **Pushdown assertions**: live tests run `diagnostics::explain` and require `Custom Scan (ParadeDB Base Scan)` or `ParadeDB Join Scan`. Top-K queries require `TopKScanExecState`. Score queries require `Scores: true`. A sequential-scan fallback fails the test. Partial-index tests that omit the repeated `WHERE` predicate must fail that same sequential-scan assertion. Unfiltered ANN tests `EXPLAIN` both the no-`WHERE` shape and the `id @@@ pdb.all()` shape. Score+vector `ORDER BY` tests require the builder rejection and, if SQL is forced, a Postgres sort fallback.
- **Parity Check**: vendor `api.json5` and assert every operator, `pdb.*` function, and tokenizer constant has a public symbol and an integration test. A second check walks the ParadeDB SQL function reference and fails when a user-facing `pdb.*` name has no public symbol. That walk includes `pdb.vector_dims`, `pdb.layer_sizes`, `pdb.background_layer_sizes`, `pdb.combined_layer_sizes`, `pdb.storage_info`, `pdb.page_info`, `pdb.find_ctid`, `pdb.merge_lock_garbage_collect`, `pdb.explain_score`, `pdb.expand`, and `pdb.synonym_expansion`.
- **Edge cases**: empty term arrays, `CONCURRENTLY` outside transactions, `use_transaction() = Some(false)` concurrent migrations, `pdb.alias` fields, invalid tokenizer names, snippet `"limit"` / `"offset"` quoting, fuzzy highlighting rejection, snippet queries without `LIMIT`, parse length cap, strict parse default, partial-index predicate repetition, vector/score `ORDER BY` rejection, mixed `pdb.agg` visibility, `quantization` layer validation, `more_like_this` JSON field rejection, JSON facet field names (`metadata.color` vs `metadata_color`), and leftover `INVALID` concurrent indexes.
- **Quality gates**: `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings`, `cargo test --doc`, `cargo hack --feature-powerset --depth 2` **per crate**, `cargo semver-checks`, `cargo deny`. Feature powerset stays per crate and caps depth so `vector` × `macros` × `migration` × `runtime` does not explode. MSRV job compiles on Rust 1.94. CI runs `cargo test --workspace`.
- **Docs**: README covers install, MSRV, TLS policy, BM25 visibility, and a `mock_items` search. Each crate CHANGELOG starts at 0.1.0. `examples/` ships runnable search, facet, vector, and hybrid programs.
- **Publish dry-run**: pull requests run `cargo publish --dry-run --locked -p sea-query-paradedb`, then the macros crate, then `sea-orm-paradedb`.

### GitHub Actions

Pull requests run PostgreSQL 17 on Rust 1.94 (core) and stable. Nightly CI runs the full matrix. After the first successful pull of `paradedb/paradedb:0.28.3-pg17`, record the image digest in the workflow and pin nightly jobs to that digest.

```yaml
strategy:
  fail-fast: false
  matrix:
    postgres-version: ["15", "16", "17", "18", "19"]
    rust-version: ["1.94", "stable"]
services:
  paradedb:
    image: paradedb/paradedb:0.28.3-pg${{ matrix.postgres-version }}
    env:
      POSTGRES_USER: postgres
      POSTGRES_PASSWORD: postgres
      POSTGRES_DB: postgres
    ports: ["5432:5432"]
    options: >-
      --health-cmd "pg_isready -h 127.0.0.1 -U postgres -d postgres"
      --health-interval 10s --health-timeout 5s --health-retries 12
```

## 9. Companion Boundary

This repository publishes `sea-query-paradedb`, `sea-orm-paradedb-macros`, and `sea-orm-paradedb`. NestRS 7.0.16 integration lives in the companion plan [`nest-rs-paradedb-plan.md`](nest-rs-paradedb-plan.md). That companion depends on the crates.io versions of these crates. This workspace keeps MSRV 1.94 and leaves TLS to the application. NestRS 1.100 and `tls-rustls-aws-lc-rs` belong to the companion repository.

Score and snippet helpers ship in 0.1.0. The companion starts after `sea-orm-paradedb` 0.2.0 is published, because Path B needs facets, vector distances, and hybrid RRF from this crate.

## 10. Operations Notes

- **Self-hosted install:** add `pg_search` to `shared_preload_libraries` in `postgresql.conf`, restart Postgres, then run `CREATE EXTENSION pg_search`. Official Docker images already load the extension. Prebuilt packages expect the latest PostgreSQL minor release in each major series.
- **VACUUM:** BM25 scores can include dead rows until `VACUUM` (or autovacuum) cleans the table. Score-sensitive tests run `VACUUM` after bulk deletes.
- **Grants:** metadata functions such as `pdb.indexes()` need `pg_stat_scan_tables`, inherited by `pg_monitor`. `pdb.verify_index` is an operator integrity scan. `pdb.merge_lock_garbage_collect` needs table `MAINTAIN` on PostgreSQL 17+ or table ownership on older versions.
- **Readiness:** application probes call `pdb.version_info()`. Metadata listings and verify scans stay off the unauthenticated probe path.
- **Score visibility:** BM25 statistics cover every indexed row. Restricted roles receive scores only from a private index, or they receive no scores.
- **Concurrent builds:** keep the session open for `CREATE INDEX CONCURRENTLY` and `REINDEX CONCURRENTLY`. PgBouncer idle timeouts can cancel the build. Drop leftover `INVALID` indexes after a cancelled concurrent rebuild.
- **Covering index:** adding or removing a field requires a rebuild. Prefer `search_idx_v2` concurrent create, validity check, then drop of the old index.
- **Progress:** `pg_stat_progress_create_index` reports `phase`, `blocks_done`, and `blocks_total` from a second session.

## 11. Phased Implementation Roadmap

The full surface is larger than a five-week 0.1.0. 0.1.0 ships tokenizers, index DDL, lexical search, modifiers, proximity, synonyms, score, snippets, and diagnostics. Aggregates, vector, hybrid RRF, and joins follow in 0.2.0. The NestRS companion starts after 0.2.0 is on crates.io.

1. **Phase 1 — Workspace, Tokenizer and Index DDL (Weeks 1–2)**  
   Scaffold the workspace at MSRV 1.94, vendor `api.json5`, implement `ValidationError`, all 13 tokenizers, token filters, and field options (`k1`, `b`, `pnorms`, `record`, `bitmap_postings`, `alias`, `columnar`, `expand_dots`), `ParadeDbIndexCreateStatement` (`USING paradedb`, JSON document and sub-path fields, arrays, expressions, composites, `VectorField`, full `WITH (...)` options including `replication`, `quantization` layer validation, and `vector_router_quantization`, partial `WHERE`), `ALTER INDEX` / `REINDEX`, synonym table DDL (`pdb.synonym_rule` plus a matching tokenizer index), `CREATE EXTENSION IF NOT EXISTS pg_search`, and `ParadeDbSchemaManagerExt` including the non-transactional concurrent helper and `use_transaction() = Some(false)` migrations. Snapshot tests plus live PG 17 tests.
2. **Phase 2 — Lexical Search, Modifiers, Proximity and Synonyms (Weeks 3–4)**  
   Implement `PdbQuery`, `ParadeDbExpr`, and `ParadeDbColumnExt` for `@@@`, `|||`, `&&&`, `===`, `###`, `##`, `##>`, query builders (`all`, `empty`, `parse`, `parse_with_field`, `match`, `match_disjunction`, `match_conjunction`, `term`, `phrase`, `regex`, `regex_phrase`, `phrase_prefix`, `phrase_array`, `range`, `range_term` value and relation forms, `term_set`, `fuzzy_term`, `more_like_this` on the unique key with full options, `exists`, `expand_subquery`), RHS modifiers (`fuzzy`, `boost`, `const`, `slop`), the `pdb.alias` column cast, parse length cap, and the synonym `pdb.expand` subquery.
3. **Phase 3 — Scoring, Snippets and Diagnostics (Weeks 5–6)**  
   Add `pdb.score`, `pdb.explain_score`, snippets with quoted `"limit"` / `"offset"` on `pdb.snippet`, `pdb.snippets`, and `pdb.snippet_positions`, snippet `LIMIT` enforcement, `ParadeDbSelectExt` score helpers, `diagnostics::explain`, and the full diagnostics set (`indexes`, `schema`, `index_fields`, `index_segments`, `index_info`, `index_created_at`, `index_created_by`, `verify_index`, `verify_all_indexes`, `synonym_expansion`, `vector_info`/`config`/`clusters`/`estimator_info`/`dims`, `merge_info`, `vacuum_info`, `layer_sizes`, `background_layer_sizes`, `combined_layer_sizes`, `storage_info`, `page_info`, `find_ctid`, `merge_lock_garbage_collect`, `version_info`). Reject fuzzy highlighting at the builder. Document BM25 score visibility.
4. **Phase 4 — Docs, Parity Audit and 0.1.0 Release (Week 7)**  
   `EXPLAIN` pushdown tests, PR CI on PG 17, nightly PG 15–19 CI, rustdoc examples, README, per-crate CHANGELOG, `examples/`, dual parity (`api.json5` plus the SQL function reference), and a **manual** first crates.io publish of `sea-query-paradedb`, then `sea-orm-paradedb-macros`, then `sea-orm-paradedb` 0.1.0. Enable release-plz and trusted publishing only after those three names exist.
5. **Phase 5 — Aggregates, Vector, Hybrid Search and Joins (Weeks 8–10) → 0.2.0**  
   Add typed `Agg`, shared `AggregateVisibility`, window facets, `pdb.combine_agg(pdb.agg(...)) OVER ()`, opt-in native aggregate pushdown (`.pdb_all(key)`), vector distances with `NULLS LAST`, both unfiltered ANN shapes, outer-query distance thresholds, Top-K tiebreakers, reciprocal rank fusion, and `JoinPushdown` helpers. Reject score+vector `ORDER BY` combinations at the builder. Publish 0.2.0 after the same parity and CI gates. Manual publish is unnecessary after 0.1.0 exists.
6. **Phase 6 — Hardening (Week 11)**  
   Feature-powerset CI, `cargo semver-checks` from 0.1.0 onward, operator notes for `VACUUM`, grants, concurrent rebuild leftovers, partial-index sequential-scan tests, image-digest pins, and trusted publishing for later release-plz runs.

## 12. Publishing with release-plz

This repository is the published project. After the crate names exist, release-plz opens the release PR, bumps versions from conventional commits, updates changelogs, tags, creates the GitHub release, and runs `cargo publish` in dependency order.

### Publish-ready crate metadata

Each published crate carries crates.io metadata before the first release:

```toml
[package]
description = "ParadeDB search for SeaORM 2.0"
license = "MIT"
repository = "https://github.com/YOUR_ORG/sea-orm-paradedb"
documentation = "https://docs.rs/sea-orm-paradedb"
readme = "README.md"
keywords = ["paradedb", "seaorm", "seaquery", "search", "postgres"]
categories = ["database"]
rust-version = "1.94"
publish = true
```

Use the matching crate name in `documentation`. Keep `YOUR_ORG` in sync with the GitHub repository.

### crates.io rules

- First publish of each crate name is manual. crates.io trusted publishing starts after each crate name exists. After 0.1.0 exists, later releases use trusted publishing.
- Every path dependency that remains after packaging needs a version. `sea-orm-paradedb` depends on versioned `sea-query-paradedb` and optional versioned `sea-orm-paradedb-macros`.
- `cargo publish` verifies the package. Keep `publish_no_verify = false`.
- Workspace crates share one version line: 0.1.0, then 0.2.0. A breaking public API change bumps the minor version while the crates are still 0.x.
- Conventional commits: `feat`, `fix`, `docs`, `chore`, `refactor`. Breaking changes use `feat!:` or a `BREAKING CHANGE:` footer.
- Git tags use `{{ package }}-v{{ version }}`, for example `sea-orm-paradedb-v0.1.0`.

### `release-plz.toml`

Each package changelog lives next to that crate's `Cargo.toml`. `changelog_path` is relative to the package directory.

```toml
[workspace]
changelog_update = true
dependencies_update = false
git_release_enable = true
git_tag_enable = true
git_tag_name = "{{ package }}-v{{ version }}"
publish = true
publish_timeout = "15m"
release_always = false
semver_check = true
semver_check_features = [[], ["default"], ["runtime", "migration", "vector", "macros"]]

[[package]]
name = "sea-query-paradedb"
changelog_path = "CHANGELOG.md"

[[package]]
name = "sea-orm-paradedb-macros"
changelog_path = "CHANGELOG.md"

[[package]]
name = "sea-orm-paradedb"
changelog_path = "CHANGELOG.md"
changelog_include = ["sea-query-paradedb", "sea-orm-paradedb-macros"]
```

`release_always = false` publishes only after the release PR merges. `dependencies_update = false` keeps dependency bumps in ordinary PRs, where CI can test them.

### `.github/workflows/release-plz.yml`

```yaml
name: Release-plz

on:
  push:
    branches: [main]

jobs:
  release-plz-release:
    name: Release-plz release
    runs-on: ubuntu-latest
    if: ${{ github.repository_owner == 'YOUR_ORG' }}
    permissions:
      contents: write
      pull-requests: read
      id-token: write
    steps:
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: dtolnay/rust-toolchain@stable
      - uses: release-plz/action@v0.5.149
        with:
          command: release
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}

  release-plz-pr:
    name: Release-plz PR
    runs-on: ubuntu-latest
    if: ${{ github.repository_owner == 'YOUR_ORG' }}
    permissions:
      contents: write
      pull-requests: write
    concurrency:
      group: release-plz-${{ github.ref }}
      cancel-in-progress: false
    steps:
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
          persist-credentials: false
      - uses: dtolnay/rust-toolchain@stable
      - uses: release-plz/action@v0.5.149
        with:
          command: release-pr
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
```

Replace `YOUR_ORG` with the GitHub owner. Enable "Allow GitHub Actions to create and approve pull requests". After the first manual publish, configure crates.io trusted publishing for all three crate names and keep `CARGO_REGISTRY_TOKEN` out of the workflow. Until trusted publishing is set, the release job may use `CARGO_REGISTRY_TOKEN` with `publish-new` and `publish-update` scopes.

### First release checklist

1. Fill crates.io metadata, README, and per-crate CHANGELOG for all three crates.
2. Reserve the three crate names with a manual 0.1.0 publish, in order: `sea-query-paradedb`, `sea-orm-paradedb-macros`, `sea-orm-paradedb`.
3. Confirm docs.rs builds for each crate.
4. Turn on trusted publishing.
5. Let release-plz own 0.1.1 and later.
6. Publish 0.2.0 before starting [`nest-rs-paradedb-plan.md`](nest-rs-paradedb-plan.md).

## 13. Out of Scope

These ParadeDB surfaces stay out of 0.1.0 and 0.2.0:

- Chunked vector search that ranks a document by its nearest chunk
- Citus / PgDog sharding helpers
- `halfvec`, `sparsevec`, and `bit` vector types
- ParadeDB 0.29 pre-release SQL, tracked on a separate branch after 0.28.3 CI is green
- SeaORM 1.1 backport, unless downstream demand requires it

## Verified Sources

- [ParadeDB GitHub Organization](https://github.com/orgs/paradedb/repositories)
- [ParadeDB Drizzle Integration](https://github.com/paradedb/drizzle-paradedb)
- [ParadeDB SQLAlchemy Integration](https://github.com/paradedb/sqlalchemy-paradedb)
- [ParadeDB Django Integration](https://github.com/paradedb/django-paradedb)
- [ParadeDB Rails Integration and api.json5](https://github.com/paradedb/rails-paradedb)
- [ParadeDB EF Core Integration](https://github.com/paradedb/efcore-paradedb)
- [ParadeDB.EntityFrameworkCore on NuGet](https://www.nuget.org/packages/ParadeDB.EntityFrameworkCore)
- [Prisma ParadeDB extension](https://github.com/prisma/orm-extension-paradedb)
- [ParadeDB Operator and Function Reference](https://www.paradedb.com/docs/reference/operators-and-functions)
- [ParadeDB SQL Function Reference](https://www.paradedb.com/docs/reference/sql-functions)
- [ParadeDB Create Index Reference](https://www.paradedb.com/docs/reference/indexing/create-index)
- [ParadeDB JSON Fields](https://www.paradedb.com/docs/reference/indexing/field-types/json)
- [ParadeDB Vector Fields](https://www.paradedb.com/docs/reference/indexing/field-types/vector)
- [ParadeDB Partial Indexes](https://www.paradedb.com/docs/reference/indexing/indexing-partial)
- [ParadeDB Configuration Reference](https://www.paradedb.com/docs/reference/configuration)
- [ParadeDB Top K Sorting](https://www.paradedb.com/docs/reference/filtering-and-sorting/top-k)
- [ParadeDB Querying Vectors](https://www.paradedb.com/docs/reference/vector/querying)
- [ParadeDB Highlighting](https://www.paradedb.com/docs/reference/full-text/highlight)
- [ParadeDB More Like This](https://www.paradedb.com/docs/reference/full-text/more-like-this)
- [ParadeDB BM25 Scoring](https://www.paradedb.com/docs/reference/full-text/score)
- [ParadeDB Query Parser](https://www.paradedb.com/docs/reference/full-text/query-parser)
- [ParadeDB All Query](https://www.paradedb.com/docs/reference/full-text/all)
- [ParadeDB Aggregates](https://www.paradedb.com/docs/reference/aggregates/overview)
- [ParadeDB Aggregate Limitations](https://www.paradedb.com/docs/reference/aggregates/limitations)
- [ParadeDB Hybrid Search / RRF](https://www.paradedb.com/docs/reference/hybrid/rrf)
- [ParadeDB Synonyms](https://www.paradedb.com/docs/reference/full-text/synonyms/getting-started)
- [ParadeDB Joins](https://www.paradedb.com/docs/reference/joins/overview)
- [ParadeDB Reindexing](https://www.paradedb.com/docs/operate/index-maintenance/reindexing)
- [ParadeDB Self-Hosted Install](https://www.paradedb.com/docs/operate/deploy/self-hosted/extension)
- [ParadeDB Limitations](https://www.paradedb.com/docs/concepts/limitations)
- [SeaORM 2.0.4 on crates.io](https://crates.io/crates/sea-orm)
- [SeaQuery 1.0.2 on crates.io](https://crates.io/crates/sea-query)
- [SeaQuery 1.0.2 Postgres index renderer](https://github.com/SeaQL/sea-query/blob/1.0.2/src/backend/postgres/index.rs)
- [sea-orm-migration 2.0.4 prelude](https://docs.rs/sea-orm-migration/2.0.4/sea_orm_migration/prelude/)
- [release-plz configuration](https://release-plz.dev/docs/config)
- [release-plz GitHub quickstart](https://release-plz.dev/docs/github/quickstart)
- [nest-rs-paradedb companion plan](nest-rs-paradedb-plan.md)

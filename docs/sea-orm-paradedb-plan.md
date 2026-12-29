# sea-orm-paradedb: Complete Implementation Plan

This repository publishes `sea-query-paradedb`, `sea-orm-paradedb-macros`, and `sea-orm-paradedb`. The workspace already implements the original 0.1.0 and 0.2.0 surfaces at version `0.2.0`. None of the three crate names exist on crates.io yet. This plan is the remaining work for the first public release.

**One phase. One release. Nothing deferred.** Behavior of existing helpers may change. Breaking public API changes are allowed because the crates are unpublished. The first crates.io versions are `0.3.0` for all three crates.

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
- https://www.paradedb.com/docs/reference/filtering-and-sorting/filtering/external-indexes
- https://www.paradedb.com/docs/reference/vector/querying
- https://www.paradedb.com/docs/reference/vector/chunked-search
- https://www.paradedb.com/docs/reference/vector/tuning
- https://www.paradedb.com/docs/reference/full-text/highlight
- https://www.paradedb.com/docs/reference/full-text/more-like-this
- https://www.paradedb.com/docs/reference/full-text/score
- https://www.paradedb.com/docs/reference/full-text/query-parser
- https://www.paradedb.com/docs/reference/full-text/all
- https://www.paradedb.com/docs/reference/full-text/synonyms/getting-started
- https://www.paradedb.com/docs/reference/aggregates/overview
- https://www.paradedb.com/docs/reference/aggregates/bucket/filters
- https://www.paradedb.com/docs/reference/aggregates/limitations
- https://www.paradedb.com/docs/reference/hybrid/rrf
- https://www.paradedb.com/docs/reference/joins/overview
- https://www.paradedb.com/docs/reference/sharding/citus
- https://www.paradedb.com/docs/operate/index-maintenance/reindexing
- https://www.paradedb.com/docs/operate/deploy/self-hosted/extension
- https://www.paradedb.com/docs/operate/deploy/logical-replication/getting-started
- https://www.paradedb.com/docs/operate/deploy/migrate-v1
- https://www.paradedb.com/docs/project/changelog/0.28.4
- https://www.paradedb.com/docs/concepts/limitations
- https://www.paradedb.com/docs/start/schema-modeling
- https://crates.io/crates/sea-orm
- https://crates.io/crates/sea-query
- https://docs.rs/sea-orm-migration/2.0.4/sea_orm_migration/prelude/
- https://release-plz.dev/docs/github/quickstart

## Table of Contents

- [1. Current Baseline](#1-current-baseline)
- [2. Target Versions and Release Shape](#2-target-versions-and-release-shape)
- [3. ParadeDB ORM Landscape](#3-paradedb-orm-landscape)
- [4. Lessons Adopted from Official ORMs](#4-lessons-adopted-from-official-orms)
- [5. Crate Naming, Workspace and Features](#5-crate-naming-workspace-and-features)
- [6. Layered Architecture](#6-layered-architecture)
- [7. Behavior Changes Allowed in 0.3.0](#7-behavior-changes-allowed-in-030)
- [8. Complete Public API](#8-complete-public-api)
- [9. Indexing, JSON and Migrations](#9-indexing-json-and-migrations)
- [10. Search, Ranking, Facets and Hybrid](#10-search-ranking-facets-and-hybrid)
- [11. Vector, Chunks and Recall](#11-vector-chunks-and-recall)
- [12. Joins, Pagination and Schema Shape](#12-joins-pagination-and-schema-shape)
- [13. Diagnostics, GUCs and Operations](#13-diagnostics-gucs-and-operations)
- [14. Macros, Types and Result Mapping](#14-macros-types-and-result-mapping)
- [15. SeaORM 1.1 Compatibility Crate](#15-seaorm-11-compatibility-crate)
- [16. Testing, CI and Parity](#16-testing-ci-and-parity)
- [17. Documentation and Examples](#17-documentation-and-examples)
- [18. Publishing](#18-publishing)
- [19. Companion Boundary](#19-companion-boundary)
- [20. Single Implementation Phase](#20-single-implementation-phase)
- [21. Completion Checklist](#21-completion-checklist)

## 1. Current Baseline

The workspace already ships, internally:

- All 13 tokenizers, token filters, field options including `expand_dots`, `search_tokenizer`, full `WITH (...)` index options, synonym DDL, concurrent migrations, and `ParadeDbSchemaManagerExt`.
- Lexical operators `@@@`, `|||`, `&&&`, `===`, `###`, `##`, `##>`, query builders, modifiers, proximity, `pdb.expand`, scoring, snippets, diagnostics, and `EXPLAIN` pushdown assertions.
- Typed `pdb.agg`, window facets, `pdb.combine_agg`, `.pdb_all(key)`, vector distances, unfiltered ANN shapes, outer distance thresholds, hybrid RRF, and join-pushdown helpers.
- Dual parity audits against vendored `api.json5` and the ParadeDB SQL function reference.

Gaps that this plan closes:

- ParadeDB `0.28.4` `pdb.json_dynamic` and `0.28.5` JSON / subquery notes are untracked. CI still pins `paradedb/paradedb:0.28.3-pg*`.
- `TARGET_PG_SEARCH_VERSION` is `0.28.3`. Floor is `0.28.1`.
- `Agg` has no typed `filters` bucket aggregation. Facet results decode as `serde_json::Value`.
- There is no SeaORM `ColumnType` / `Value` mapping for `pdb.vector(N)`, so entities still treat embeddings as raw SQL.
- There is no `#[derive(ParadeDbIndex)]`, no multi-field search helper, no autocomplete helper, no keyset pagination, and no chunked vector search helper.
- Session GUC helpers, recall measurement, exact-search mode, Citus helpers, logical-replication DDL helpers, V1 SQL rewrite helpers, and `pg_stat_progress_create_index` polling are missing.
- `sea-query` `postgres-range` stays off because `sea-query-sqlx` 0.9.1 cannot bind native ranges. `BoundRange` currently binds text and casts.
- Default features omit `vector` and `macros`.
- Checked fetch is opt-in. Ordinary `Select::all` still runs scored queries that lack `LIMIT`.
- Live tests seed tables by hand. They do not call `pdb.create_paradedb_test_table`.
- SeaORM 1.1 users have no crate.
- The plan file still describes six unfinished phases.

## 2. Target Versions and Release Shape

| Item | Value |
| --- | --- |
| First public version | `0.3.0` for all three crates |
| SeaORM | `2.0.x` (2.0.4+) and `sea-orm-migration` 2.0.x |
| SeaQuery | `1.0.x` (1.0.2+) |
| SeaORM 1.1 crate | `sea-orm-1-paradedb` 0.3.0, same workspace |
| PostgreSQL | 15, 16, 17, 18, 19 |
| `pg_search` floor | `0.28.4` |
| `pg_search` target | latest stable `0.28.x` at implementation time; currently `0.28.4`, with `0.28.5` JSON/`expand_dots` and scalar-subquery notes already in the docs |
| CI image | `paradedb/paradedb:<target>-pg17` on PRs; `paradedb/paradedb:<target>-pg{15..19}` nightly |
| MSRV | Rust `1.94.0`, Edition 2024 |
| License | MIT |

Raise `MIN_PG_SEARCH_VERSION` to `0.28.4`. Raise `TARGET_PG_SEARCH_VERSION` to the latest stable `0.28.x` whose image exists for PG 15–19. Pin that image digest in CI after the first successful pull. Track `0.29` pre-releases on a nightly optional job that is allowed to fail; keep the required matrix on the stable image.

`pdb.create_paradedb_test_table()` default table name changed in 0.28.4 from `bm25_test_table` to `paradedb_test_table`. Live fixtures always pass `table_name` explicitly.

## 3. ParadeDB ORM Landscape

| Repository | Package | Stack | Notes |
| --- | --- | --- | --- |
| drizzle-paradedb | `@paradedb/drizzle-paradedb` | TypeScript · Drizzle | search, indexing, tokenizer, diagnostics |
| sqlalchemy-paradedb | `sqlalchemy-paradedb` | Python · SQLAlchemy 2 | search, indexing, tokenizer, vector, facets, diagnostics |
| django-paradedb | `django-paradedb` | Python · Django | ParadeDB expressions, indexes, vector, diagnostics |
| rails-paradedb | `rails-paradedb` | Ruby · Rails | `.search` / `.nearest`, `add_paradedb_index`, `api.json5` |
| efcore-paradedb | `ParadeDB.EntityFrameworkCore` | C# · EF Core | `EF.Functions.*`, index helpers, diagnostics |
| prisma-paradedb | WIP | TypeScript | starter only |
| prisma/orm-extension-paradedb | `@prisma/orm-extension-paradedb` | Prisma ORM 8 | BM25 match/score helpers |

Official ParadeDB ORM packages use `<orm>-paradedb`, MIT, PostgreSQL 15+. This crate matches that naming and license. Parity uses two layers:

1. Vendor `rails-paradedb` `api.json5`. Recount operators, `pdb.*` functions, and types from the checked-in file on every parity run.
2. Walk the ParadeDB SQL Function Reference plus JSON, vector, hybrid, join, Citus, and configuration pages. Every user-facing `pdb.*` name, cast, GUC, and index option has a public Rust symbol and a test.

`api.json5` omits many SQL names, including `pdb.empty`, `pdb.match`, `pdb.json_dynamic`, `pdb.schema`, `pdb.vector_dims`, `pdb.layer_sizes`, `pdb.storage_info`, `pdb.find_ctid`, and `pdb.merge_lock_garbage_collect`. Implement the full surface. Keep `api.json5` as the shared subset check.

## 4. Lessons Adopted from Official ORMs

- Four namespaces: `search`, `indexing`, `tokenizer`, `diagnostics`, plus `prelude`.
- Quote reserved named args `"limit"` and `"offset"` on `pdb.snippet`, `pdb.snippets`, and `pdb.snippet_positions`.
- Window facets inline escaped JSON in `OVER ()`. Standalone `pdb.agg($1::jsonb)` binds a parameter. Every `pdb.agg` in one query uses the same `AggregateVisibility`.
- Full index `WITH (...)` options, including `search_tokenizer`, `quantization`, `vector_router_quantization`, and `replication`.
- Native columns use `pdb.vector(N)`. Existing pgvector columns keep `vector(N)` and `vector_*_ops`.
- Edge cases: empty term arrays return 0 rows; `CONCURRENTLY` runs outside transactions; `pdb.alias` multi-tokenizer fields; synonym `pdb.expand` subqueries; `more_like_this` on the unique key; strict rejection of invalid modifiers and tokenizer names.
- `diagnostics::explain` asserts `Custom Scan`, `TopKScanExecState`, `Scores: true`, `ParadeDB Join Scan`, `ParadeDB Aggregate Scan`, and chunked `distinct_by`.

## 5. Crate Naming, Workspace and Features

- `sea-query-paradedb`: SQL AST, tokenizers, DDL, no async runtime, no `sqlx`.
- `sea-orm-paradedb`: SeaORM 2.0 facade.
- `sea-orm-paradedb-macros`: derive macros.
- `sea-orm-1-paradedb`: SeaORM 1.1 / SeaQuery 0.32 facade over the same SQL crate where types allow, otherwise a dedicated 0.32 renderer.

```toml
[workspace]
members = [
  "crates/sea-query-paradedb",
  "crates/sea-orm-paradedb",
  "crates/sea-orm-paradedb-macros",
  "crates/sea-orm-1-paradedb",
]
resolver = "3"

[workspace.package]
version = "0.3.0"
edition = "2024"
rust-version = "1.94"
license = "MIT"
```

`sea-orm-paradedb` default features become `["migration", "runtime", "vector", "macros"]`. Query-only apps still set `default-features = false` and enable `runtime`.

Enable `sea-query` `postgres-range` in this phase. If `sea-query-sqlx` still cannot bind `Value::Range`, keep `BoundRange` as the bind path and add a native-range path behind a crate feature `native-range` that unit tests cover with `PostgresQueryBuilder`. When sqlx gains range binds, make native binds the default and keep `BoundRange` as a validated constructor.

Publish order: `sea-query-paradedb`, `sea-orm-paradedb-macros`, `sea-orm-paradedb`, then `sea-orm-1-paradedb`. Path dependencies that survive packaging carry `version = "0.3.0"`.

TLS stays with the application. These crates enable `runtime-tokio` and `sqlx-postgres` without choosing `tls-rustls` or `tls-native-tls`.

## 6. Layered Architecture

```mermaid
flowchart LR
  app["SeaORM 2.0 app"]
  app1["SeaORM 1.1 app"]
  nest["nest-rs-paradedb companion"]
  orm["sea-orm-paradedb"]
  orm1["sea-orm-1-paradedb"]
  query["sea-query-paradedb"]
  pg["ParadeDB PG 15-19 pg_search 0.28.4+"]
  app --> orm
  app1 --> orm1
  nest --> orm
  orm --> query
  orm1 --> query
  query --> pg
```

```text
sea-orm-paradedb/
├── Cargo.toml
├── rust-toolchain.toml
├── README.md
├── CHANGELOG.md
├── release-plz.toml
├── api.json5
├── deny.toml
├── examples/
├── docs/sea-orm-paradedb-plan.md
├── crates/
│   ├── sea-query-paradedb/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── error.rs
│   │       ├── expr.rs
│   │       ├── query.rs
│   │       ├── search.rs
│   │       ├── proximity.rs
│   │       ├── tokenizer.rs
│   │       ├── json.rs              # pdb.json_dynamic
│   │       ├── indexing.rs
│   │       ├── agg.rs
│   │       ├── vector.rs
│   │       ├── chunk.rs            # chunked / distinct_by search
│   │       ├── synonym.rs
│   │       ├── join.rs
│   │       ├── hybrid.rs
│   │       ├── page.rs             # keyset / search_after
│   │       ├── guc.rs              # SET / RESET / SHOW builders
│   │       ├── citus.rs
│   │       ├── replication.rs
│   │       ├── migrate_v1.rs
│   │       └── diagnostics.rs
│   ├── sea-orm-paradedb/
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── select_ext.rs
│   │       ├── column_ext.rs
│   │       ├── entity_ext.rs
│   │       ├── types.rs            # PdbVector, ColumnType helpers
│   │       ├── facet.rs            # typed facet decode
│   │       ├── diagnostics.rs
│   │       ├── session.rs          # GUC, exact search, recall
│   │       ├── migration.rs
│   │       └── error.rs
│   ├── sea-orm-paradedb-macros/
│   │   └── src/lib.rs              # ParadeDbSearchResult, ParadeDbIndex, ParadeDbEntity
│   └── sea-orm-1-paradedb/
└── tests/
```

## 7. Behavior Changes Allowed in 0.3.0

These changes are required. They break 0.2.0 callers. 0.2.0 was never published.

1. **Checked fetch is the default documented path.** `pdb_all_checked`, `pdb_into_model_checked`, `pdb_one_checked`, and `pdb_into_model_one_checked` stay. Add `ParadeDbEntityExt::find_checked()` that returns a select already wrapped for validation. README and rustdoc examples use the checked path only.
2. **Score, snippet, facet, and vector Top-K helpers apply `LIMIT` themselves** when the caller passes the page size. `pdb_order_by_score_desc_with_tiebreak` gains a required `limit`. `pdb_limit` remains for queries that already have `ORDER BY`.
3. **Default features include `vector` and `macros`.**
4. **`pg_search` floor is `0.28.4`.** Live tests fail below the floor when `PARADEDB_REQUIRE_FLOOR=1`.
5. **Hybrid RRF requires at least two branches and a `LIMIT`.** Named `.text()` / `.vector()` stay. Additional `.branch()` calls are first-class. Linear fusion ships beside RRF.
6. **Facet helpers return typed `FacetResult` values** in addition to raw JSON. `pdb_agg_as` keeps the JSON projection. `pdb_facets` decodes.
7. **`pdb.score` projections require an explicit `ScoreVisibility` argument:** `PrivateIndex` or `Omit`. Helpers refuse to project scores under `Omit`.
8. **OFFSET on Top-K queries is capped** at a documented maximum (default 1000). Deep pages use keyset pagination.
9. **Unfiltered ANN defaults to `UnfilteredAnnShape::PdbAll`** so aggregate and hybrid branches share one shape. `NoWhere` remains available and still rejects an existing `WHERE`.
10. **Join helpers emit SeaORM `join` / `left_join` / `right_join` / `full_outer_join` plus `LIMIT` and pushdown validation** instead of leaving join SQL to the caller.
11. **Partial-index builders return the `WHERE` predicate** so query helpers AND it automatically when the caller opts in with `.pdb_partial(index)`.

## 8. Complete Public API

### Operators and distances

| SQL | Rust |
| --- | --- |
| `@@@` | `col.pdb_search(query)` / `Entity::pdb_search(query)` |
| `\|\|\|` / `&&&` | `pdb_match_any` / `pdb_match_all` |
| `===` | `pdb_term` / `pdb_term_set` |
| `###` | `pdb_phrase` |
| `##` / `##>` | `prox.within` / `within_ordered` |
| `<->` / `<=>` / `<#>` | `l2_distance` / `cosine_distance` / `inner_product` |

`===` treats the right-hand string as a finalized token. Empty term arrays return 0 rows. `pdb.all()` and `pdb.parse()` accept a key column or the table name on the left of `@@@`.

### Query builders

Keep every existing builder: `all`, `empty`, `parse`, `parse_with_field`, `match`, `match_disjunction`, `match_conjunction`, `term`, `phrase`, `regex`, `regex_phrase`, `phrase_prefix`, `phrase_array`, `range`, `range_term`, `term_set`, `fuzzy_term`, `more_like_this`, `exists`, `expand_subquery`, proximity builders, and modifier casts `fuzzy` / `boost` / `const` / `slop` / `alias`.

Add:

- `search::multi_match(fields, text, MultiMatchOptions)` that emits a single `OR` of per-field predicates so Top-K stays on one query level.
- `search::autocomplete(col, prefix, AutocompleteOptions)` using `edge_ngram` fields plus `pdb.phrase_prefix`.
- `search::boolean()` with `must` / `should` / `must_not` that renders SQL `AND` / `OR` / `NOT` of ParadeDB predicates. ParadeDB lowers those to Tantivy boolean queries.
- `search::tokenize_preview(text, tokenizer)` emitting `'text'::pdb.simple::text[]` for debugging.
- `PdbQuery` combinators `and`, `or`, `not` for `@@@` right-hand sides that ParadeDB accepts as nested parser expressions.

`pdb.parse` stays strict by default, binds the query text, and caps length at 512. `lenient => true` is opt-in.

### Scoring, snippets, aggregates

Keep `pdb.score`, `pdb.explain_score`, snippets, `pdb.agg`, window facets, and `pdb.combine_agg`.

Add:

- `Agg::filters([(name, predicate), ...])` for the Elasticsearch `filters` bucket.
- Typed decode structs: `TermsFacet`, `RangeFacet`, `HistogramFacet`, `DateHistogramFacet`, `MetricValue`, `StatsFacet`, `PercentilesFacet`, `CardinalityFacet`, `TopHitsFacet`, `FiltersFacet`.
- `search::score_sum` / `score_weighted` already exist for joins; expose the same helpers on single-table multi-field queries.
- Highlighting still rejects fuzzy queries and requires `LIMIT`.

BM25 statistics cover every indexed row, including RLS-hidden rows and dead tuples until `VACUUM`. `ScoreVisibility::PrivateIndex` is required to project scores.

### Hybrid

Keep RRF with default `k = 60`. Fetch 100–200 candidates per branch for a top-10 result. Both branches share eligibility filters. The vector branch uses `id @@@ pdb.all()` when it has no other ParadeDB predicate.

Add:

- `hybrid::linear()` with min-max or z-score normalization of BM25 and distance, then a weighted sum.
- N-branch fusion: extra lexical fields, extra vector columns stored in sibling chunk tables, and a recency branch ordered by an indexed timestamp.
- `EXPLAIN` on every branch requires `TopKScanExecState`.

### Tokenizers and field options

Keep all 13 tokenizers and every token filter. `literal` rejects token filters. `record=freq` or `record=basic` makes phrase and proximity queries error. Enable `columnar=true` on text or JSON fields used in joins, facets, aggregates, or Top-K text sorts. Enable `pnorms=true` on BM25 Top-K text fields.

JSON keys with literal dots use `expand_dots=false` on `0.28.5+`. Search those keys with escaped dots in `pdb.parse`.

## 9. Indexing, JSON and Migrations

`ParadeDbIndexCreateStatement` continues to render `CREATE INDEX [CONCURRENTLY] [IF NOT EXISTS] ... USING paradedb (...) [WITH (...)] [WHERE ...]`, plus `DROP`, `ALTER INDEX ... SET`, `REINDEX`, and `REINDEX CONCURRENTLY`.

Add:

- `ParadeDbField::json_dynamic(column, JsonDynamicRules)` rendering `pdb.json_dynamic(...)`. Rules: `match_key`, `match_path`, typed matches `i64` / `u64` / `f64` / `bool` / `date` / tokenizer, `fallback_tokenizer` last, optional `alias`. First matching rule wins. Requires `pg_search` 0.28.4+.
- `json_dynamic` live tests that add a new JSON key after index creation and query it without rebuild.
- Composite-type DDL helper `indexing::create_composite_type` for 32+ columns.
- Scalar-to-text alias helper: index `(customer_id::pdb.literal('alias=customer_id_text'))` beside `customer_id` so `pdb.agg` can bucket a numeric id.
- `lower(col)` literal expression helper for case-insensitive Top-K.
- Partial-index predicate object returned from the builder.
- Zero-downtime rebuild orchestrator: create `*_v2` concurrently, poll `pg_stat_progress_create_index`, require `indisvalid` / `indisready` / `indislive`, drop the old index, drop leftover `INVALID` indexes after cancellation.
- `ALTER EXTENSION pg_search UPDATE` helper and a version probe that reports floor, target, and feature gates (`json_dynamic`, `expand_dots`, scalar subquery in joins).
- pgvector conversion migration: drop ParadeDB index, `ALTER COLUMN ... TYPE pdb.vector(N)`, recreate with `pdb.vector_*_ops`.
- Synonym table helpers stay. One synonym index per tokenizer. Document `paradedb.synonyms_max_alternatives` and `paradedb.synonyms_max_rules_per_key`.

Concurrent migrations still set `use_transaction() = Some(false)`. Vector indexes that partition by a scalar still set and reset `paradedb.vector_allow_scalar_partition` on one pinned connection.

Search indexes that call `pdb.score()` include a unique key column.

## 10. Search, Ranking, Facets and Hybrid

Top-K rules stay in force:

1. The query has a `LIMIT`.
2. A ParadeDB operator is present at the same query level as `ORDER BY ... LIMIT`.
3. Every `ORDER BY` column is indexed and columnar. Text sorts use `literal` / `literal_normalized` and a byte-ordered collation. Helpers emit `COLLATE "C"` when asked.
4. Indexed `lower(col)` is a supported text sort.
5. A range column receives Top-K only as the leading `ORDER BY` key.
6. JSON subfield sorts go through an aliased projected expression.
7. Score and distance sorts add an indexed integer tiebreaker.
8. Field Top-K pushes at most 3 `ORDER BY` columns. Vector search allows distance plus 4 tiebreakers.
9. Deep `OFFSET` becomes keyset pagination.

Add `page::SearchAfter` that takes the last row’s sort keys and emits a keyset predicate that keeps Top-K. Offset pagination remains for the first pages and is capped.

Multi-field search uses `OR` in one query. Helpers refuse `UNION ALL` of per-field searches followed by an outer sort, because that shape loses Top-K.

`CASE` ordering helpers emit one Top-K branch per discrete value and merge with `UNION ALL`, matching the ParadeDB Top-K docs.

Facet rules stay: window facets use `OVER ()`; grouped facets use `pdb.combine_agg`; JSON `OVER ()` literals are inlined and escaped; `literal` / `literal_normalized` or columnar JSON is required for terms facets; `metadata.color` and aliased `metadata_color` stay distinct.

## 11. Vector, Chunks and Recall

Keep L2, cosine, and inner-product distances, `NULLS LAST`, required `LIMIT`, score+vector rejection, and outer-query distance thresholds.

Add:

- SeaORM entity field type `PdbVector` with dimensions, `FromQueryResult`, and bind support. `ColumnTrait` distance methods accept `PdbVector` and `Vec<f32>`.
- Scalar-subquery query vectors: `ORDER BY embedding <=> (SELECT embedding FROM items WHERE id = $1)`. On `0.28.5+`, the same shape is valid in joins and chunked search. Live tests cover both the supported and unsupported server versions through the version probe.
- `vector::exact(...)` that runs `SET LOCAL paradedb.enable_custom_scan = off` inside a transaction and returns brute-force neighbors.
- `vector::recall_at_k(...)` that compares exact and indexed neighbor ids for a sample of query vectors and probe budgets.
- Session helpers for `paradedb.vector_cluster_max_probe` and `paradedb.vector_adaptive_probing`.
- `EXPLAIN (ANALYZE, VERBOSE)` parser for the `Vector Search` group: segments, clusters probed, stop reason, rows scored.
- Chunked search: `chunk::nearest_documents(document_id, embedding, metric, limit)` emitting `GROUP BY document_id`, `MIN(distance)`, `WHERE document_id IS NOT NULL`, `ORDER BY distance, document_id LIMIT k`. Live `EXPLAIN` requires `ParadeDB Aggregate Scan` and `distinct_by=document_id`.
- Index both `document_id` and `embedding` on the chunk table.

Vector `ORDER BY` requirements stay: `LIMIT`, distance first, ascending, `NULLS LAST`, matching opclass, literal / bind / non-correlated subquery, no `pdb.score()` mix, at most four indexed tiebreakers, no distance predicate in `WHERE`.

### halfvec, sparsevec, bit

ParadeDB’s roadmap lists pgvector `halfvec`, `sparsevec`, and `bit` as unfinished, and current docs mark `ORDER BY embedding::halfvec(...)` as an unsupported vector-index shape. This phase still ships:

- Rust types `PdbHalfVec`, `PdbSparseVec`, `PdbBitVec` with dimension checks and literal formatting.
- DDL helpers that emit those column types.
- Distance helpers that compile to the matching operators.
- A runtime capability probe. When the server rejects the type or falls back to a Postgres sort, helpers return `ValidationError::UnsupportedVectorType` with the server version. Live tests assert the probe result on the pinned image.
- When a later `0.28.x` image accepts these types inside `USING paradedb`, the same helpers start requiring Top-K pushdown. No second implementation pass.

Native `pdb.vector(N)` and pgvector `vector(N)` remain the accelerated path on current servers.

## 12. Joins, Pagination and Schema Shape

Join pushdown requires a ParadeDB index on every participating table, a ParadeDB operator or vector `ORDER BY`, indexed join/filter/`ORDER BY` columns, columnar text/JSON, and `LIMIT` on row-returning joins. Supported types: inner, left, right, full, semi, anti, cross.

Add SeaORM helpers:

- `Entity::pdb_join(...)` for inner / left / right / full with `JoinPushdown` validation.
- Existing `semi_in` / `semi_exists` / `anti_not_in` / `anti_not_exists`.
- Score-ordered joins with `+`, `*`, positive constants, and `COALESCE(pdb.score(...), 0)` on outer joins.
- Rank-join session helper `SET LOCAL paradedb.rank_join_min_rows = 0` for tests on small fixtures.
- Partitioned-join setup: both indexes `partition_by` the equi-join keys.
- Top-K then join: CTE that limits the search table first, then joins a table that has no ParadeDB index.
- `LATERAL unnest` helper for indexed array columns.

Schema-modeling helpers document and generate:

- Normalized per-table indexes for `1:N` / `M:N`.
- Array / JSONB columns for owned multi-values.
- Materialized-view index helper for shapes outside join pushdown.

External-index filters: helpers AND a ParadeDB predicate with a GiST `ltree` or geometric predicate so ParadeDB can combine a bitmap index scan. `OR` / `NOT` of external filters stay ordinary SQL; docs state that ParadeDB currently combines external indexes only under `AND`.

Citus helpers:

- `citus::create_distributed_table(table, distribution_column)`.
- `citus::create_paradedb_index_after_distribute(...)`.
- `EXPLAIN` assertion for `Citus Adaptive` plus per-shard `ParadeDB Base Scan`.
- Docs: `shared_preload_libraries = 'citus,pg_search'`, composite primary keys that include the distribution column, and the Citus columnar-table limitation.

PgDog: document connection routing. No custom pooler protocol in this crate. Provide a readiness query that works through a transaction pooler, and a warning that concurrent index builds need a session-mode connection.

Logical replication helpers (PostgreSQL 17+ subscriber):

- Publication / subscription DDL for selected tables.
- Bootstrap wait: initial copy complete, then create ParadeDB indexes on the subscriber.
- Schema-change checklist: apply DDL on publisher and subscriber; indexes are not replicated.
- Monitoring queries for apply lag.

## 13. Diagnostics, GUCs and Operations

Keep every existing diagnostics helper, including `pdb.index_layer_info`.

Add typed GUC helpers for every setting on the ParadeDB configuration page, grouped as:

- Planner: `enable_custom_scan`, `enable_aggregate_custom_scan`, `enable_join_custom_scan`, `enable_rank_join`, `planner_warnings`, `enable_filter_pushdown`, `enable_segment_pruning`.
- Top-K, aggregates, synonyms, vector, parallel / MPP, columnar exec, term-set pushdown, index maintenance.
- `pdb.enable_connect_banner` on PostgreSQL 17+.

Each helper emits `SET LOCAL`, `SET`, `RESET`, or `SHOW`. Tests set `paradedb.planner_warnings = error` so deprecated V1 SQL and failed pushdown fail the session.

V1 migration helpers rewrite `USING bm25`, `paradedb.term`, `paradedb.score`, and deprecated `paradedb.*` maintenance functions to the `pdb` API. Snapshot tests cover the rewrite table from the official migrate-v1 page.

Operations helpers:

- `VACUUM` / `ANALYZE` after bulk deletes in score-sensitive tests.
- Grant helpers for `pg_stat_scan_tables`, `pg_monitor`, and `MAINTAIN`.
- Readiness probe: `pdb.version_info()` only.
- Merge-lock garbage collect.
- Index rebuild progress from a second connection.

Self-hosted install notes stay: `pg_search` in `shared_preload_libraries`, then `CREATE EXTENSION pg_search`.

## 14. Macros, Types and Result Mapping

Keep `#[derive(ParadeDbSearchResult)]` with `score`, `explain_score`, `snippet`, `snippets`, `snippet_positions`, and `distance`.

Add:

- `#[paradedb(facet)]` and `#[paradedb(rrf_score)]`.
- `#[derive(ParadeDbIndex)]` on a SeaORM entity that generates `ParadeDbIndex` DDL from field attributes: `key`, `tokenizer`, `literal`, `columnar`, `alias`, `json`, `json_dynamic`, `vector(metric, dimensions)`, `partition_by`, `partial`.
- `#[derive(ParadeDbEntity)]` that implements `ParadeDbEntityExt` search defaults: key column, default text field, default vector field.
- Compile-fail tests for invalid attribute combinations.

`PdbVector` implements SeaORM `TryGetable` / `IntoActiveValue` equivalents used by 2.0. Dimension mismatches fail at bind or decode time.

## 15. SeaORM 1.1 Compatibility Crate

`sea-orm-1-paradedb` targets SeaORM 1.1 and SeaQuery 0.32. It exposes the same search, index, score, snippet, facet, vector, hybrid, and migration helpers using `SimpleExpr` instead of SeaQuery 1.0 `Expr`. Shared validation, tokenizers, and SQL string rendering live in `sea-query-paradedb` behind a `sea-query-0-32` feature that compiles the renderer without SeaQuery 1.0 types.

This crate is part of the same 0.3.0 release. CI tests it on Rust 1.94 with a SeaORM 1.1 lockfile job.

## 16. Testing, CI and Parity

- **Tier 1:** `insta` snapshots for every operator, tokenizer, `json_dynamic` rule, aggregate, hybrid CTE, chunked search, keyset page, GUC statement, Citus DDL, V1 rewrite, and `CREATE INDEX USING paradedb`.
- **Tier 2:** live tests on the pinned ParadeDB image. Seed with `CALL pdb.create_paradedb_test_table(...)`. Cover indexing, JSON dynamic keys, lexical search, autocomplete, synonyms, facets including `filters`, vector ANN, exact search, recall, chunked search, hybrid RRF and linear fusion, every join type, Citus when the extension is present, diagnostics, GUCs, concurrent rebuild, and partial-index fallback.
- **Pushdown:** sequential-scan fallback fails the test. Top-K requires `TopKScanExecState`. Score queries require `Scores: true`. Chunked search requires `distinct_by`. Join queries require `ParadeDB Join Scan`.
- **Parity:** `api.json5` plus the SQL function reference plus `pdb.json_dynamic` plus every configuration GUC.
- **Edge cases:** empty term arrays, concurrent DDL, alias fields, invalid tokenizers, snippet quoting, fuzzy highlighting, missing `LIMIT`, parse length, mixed agg visibility, quantization layers, `more_like_this` JSON fields, JSON facet names, leftover `INVALID` indexes, OFFSET cap, keyset stability, `expand_dots=false`, score visibility refusal, halfvec capability probe.
- **Quality gates:** `cargo fmt --check`, `clippy -D warnings`, `cargo test --doc`, `RUSTDOCFLAGS=-D warnings`, per-crate `cargo hack --feature-powerset --depth 2`, `cargo semver-checks` after 0.3.0 exists, `cargo deny`.
- **PR CI:** PG 17, Rust 1.94 and stable, live ignored tests, examples.
- **Nightly:** PG 15–19 × Rust 1.94/stable on the pinned digest. Optional 0.29 job may fail.
- **Windows:** `cargo test --workspace --all-features` on `windows-latest` without a live ParadeDB service. Live tests stay on Linux CI and the existing local ParadeDB instance.

Local live tests use the already running ParadeDB:

```powershell
$env:PARADEDB_TEST_URL='postgres://db:db@127.0.0.1:5432/sea_orm_paradedb_test'
cargo test -p sea-orm-paradedb --test live_pg17 --all-features -- --ignored --nocapture
```

Create or reuse `sea_orm_paradedb_test`. Enable `pg_search` there. Keep application data in `db`.

## 17. Documentation and Examples

README covers install, MSRV, TLS, BM25 visibility, checked fetch, `mock_items` search, facets, vector, hybrid, chunked search, and the SeaORM 1.1 crate.

Runnable examples:

- `mock_items_search`
- `facets_vector_hybrid`
- `lexical_search`
- `scoring_snippets_diagnostics`
- `chunked_search`
- `autocomplete`
- `rebuild_index`
- `citus_search` (runs when Citus is installed; otherwise prints SQL)
- `sea-orm-1` search example

Each public module keeps a compiling rustdoc example. CHANGELOG entries start at 0.3.0 for the public release and retain the internal 0.1.0 / 0.2.0 history.

## 18. Publishing

The crates are unpublished. First publish is manual, in order:

1. `sea-query-paradedb` 0.3.0
2. `sea-orm-paradedb-macros` 0.3.0
3. `sea-orm-paradedb` 0.3.0
4. `sea-orm-1-paradedb` 0.3.0

Each crate carries crates.io metadata, README, LICENSE, and CHANGELOG. Path dependencies keep versions. `cargo publish --dry-run --locked` runs on PRs once names exist.

After the names exist, enable crates.io trusted publishing, keep `CARGO_REGISTRY_TOKEN` out of the workflow, and let release-plz own 0.3.1 and later. Tags use `{{ package }}-v{{ version }}`. Conventional commits: `feat`, `fix`, `docs`, `chore`, `refactor`. Breaking changes use `feat!:`.

`release-plz.toml` adds the SeaORM 1.1 package. `semver_check_features` includes the new default set `["runtime", "migration", "vector", "macros"]`.

## 19. Companion Boundary

This repository publishes the four crates above. NestRS integration lives in the companion plan `nest-rs-paradedb-plan.md` and starts after `sea-orm-paradedb` 0.3.0 is on crates.io. NestRS 1.100 and its TLS stack stay in that companion repository. This workspace keeps MSRV 1.94 and leaves TLS to the application.

## 20. Single Implementation Phase

All remaining work lands in one phase and ships as 0.3.0. Implement in this order so later items can use earlier APIs. Do not cut a release between items.

1. **Baseline and version bump.** Set workspace version `0.3.0`. Raise `pg_search` floor to `0.28.4` and target to the latest stable `0.28.x` image. Pin CI digests. Switch live fixtures to explicit `pdb.create_paradedb_test_table` names. Enable default `vector` and `macros`.
2. **Behavior and fetch path.** Checked fetch as the documented default, helper-applied `LIMIT`, `ScoreVisibility`, OFFSET cap, unfiltered ANN default `PdbAll`, partial-index predicate reuse.
3. **JSON and indexing.** `pdb.json_dynamic`, `expand_dots=false` query escaping, composite types, scalar text aliases, `lower(col)`, rebuild orchestrator, progress polling, `ALTER EXTENSION` update, pgvector-to-`pdb.vector` conversion.
4. **Types and macros.** `PdbVector` SeaORM mapping, `ParadeDbIndex` and `ParadeDbEntity` derives, facet / RRF result attributes, compile-fail tests.
5. **Search UX.** Multi-field `OR` search, boolean combinators, autocomplete, tokenize preview, keyset pagination, `CASE` Top-K merge, Top-K-then-join CTE.
6. **Facets.** Typed `Agg::filters`, typed facet decode, `pdb_facets` SeaORM helper.
7. **Vector completeness.** Scalar-subquery vectors, exact search, recall measurement, probe-budget session helpers, `EXPLAIN ANALYZE` vector parser, chunked `distinct_by` search, halfvec / sparsevec / bit types with capability probe.
8. **Hybrid.** Linear fusion, N-branch RRF, extra recency branch, shared filters, EXPLAIN on every branch.
9. **Joins and distribution.** SeaORM join helpers for every join type, rank-join test GUC, partitioned joins, `LATERAL unnest`, external-index `AND` helpers, Citus helpers, PgDog session notes, logical-replication DDL and lag queries.
10. **Session, GUCs, V1 rewrite, operations.** Full GUC helper set, `planner_warnings = error` in tests, V1 SQL rewrite, grants, `VACUUM`, readiness, merge-lock GC.
11. **Ranges.** Enable `postgres-range` rendering; native binds when sqlx allows; keep validated `BoundRange`.
12. **SeaORM 1.1 crate.** `sea-orm-1-paradedb` with the same public search and migration surface.
13. **Parity, docs, examples, CI.** Dual parity including `json_dynamic` and GUCs, Windows unit-test job, nightly matrix on the new image, README, rustdoc, examples, CHANGELOG.
14. **Publish 0.3.0.** Manual first publish of all four crates, docs.rs check, trusted publishing, release-plz for later patches.

Breaking API cleanup happens inside these items. Snapshot tests update in the same change as the behavior change.

## 21. Completion Checklist

The phase is complete only when every item below is true:

- [ ] Workspace version is `0.3.0` and `pg_search` floor/target match section 2.
- [ ] `pdb.json_dynamic` builds, snapshots, and live-queries a key added after index creation.
- [ ] `PdbVector` round-trips through a SeaORM entity on `pdb.vector(N)`.
- [ ] `#[derive(ParadeDbIndex)]` emits the same SQL as the handwritten `mock_items` index.
- [ ] Multi-field search, autocomplete, boolean combinators, and keyset pagination have snapshot and live tests.
- [ ] Typed facets decode terms, ranges, histograms, metrics, and `filters`.
- [ ] Chunked search `EXPLAIN` shows `distinct_by`.
- [ ] Exact search and `recall_at_k` run against the live instance.
- [ ] Linear fusion and N-branch RRF keep Top-K on every branch.
- [ ] Every join type has a SeaORM helper and a live `ParadeDB Join Scan` assertion.
- [ ] GUC helpers cover the configuration reference; tests run with `planner_warnings = error`.
- [ ] Citus helpers snapshot; live Citus tests run when the extension is installed and skip with a recorded reason otherwise.
- [ ] Logical-replication helpers emit publication, subscription, bootstrap, and lag SQL.
- [ ] halfvec / sparsevec / bit helpers exist and the capability probe matches the live server.
- [ ] `sea-orm-1-paradedb` compiles and its search example runs.
- [ ] Dual parity reports zero missing symbols.
- [ ] PR CI, nightly matrix, Windows unit tests, fmt, clippy, rustdoc, deny, and publish dry-run pass.
- [ ] README and examples match the 0.3.0 API.
- [ ] The four crates are ready for the manual 0.3.0 publish described in section 18.

## Verified Sources

- [ParadeDB GitHub Organization](https://github.com/orgs/paradedb/repositories)
- [ParadeDB Drizzle Integration](https://github.com/paradedb/drizzle-paradedb)
- [ParadeDB SQLAlchemy Integration](https://github.com/paradedb/sqlalchemy-paradedb)
- [ParadeDB Django Integration](https://github.com/paradedb/django-paradedb)
- [ParadeDB Rails Integration and api.json5](https://github.com/paradedb/rails-paradedb)
- [ParadeDB EF Core Integration](https://github.com/paradedb/efcore-paradedb)
- [ParadeDB Operator and Function Reference](https://www.paradedb.com/docs/reference/operators-and-functions)
- [ParadeDB SQL Function Reference](https://www.paradedb.com/docs/reference/sql-functions)
- [ParadeDB Create Index Reference](https://www.paradedb.com/docs/reference/indexing/create-index)
- [ParadeDB JSON Fields](https://www.paradedb.com/docs/reference/indexing/field-types/json)
- [ParadeDB Vector Fields](https://www.paradedb.com/docs/reference/indexing/field-types/vector)
- [ParadeDB Partial Indexes](https://www.paradedb.com/docs/reference/indexing/indexing-partial)
- [ParadeDB Configuration Reference](https://www.paradedb.com/docs/reference/configuration)
- [ParadeDB Top K Sorting](https://www.paradedb.com/docs/reference/filtering-and-sorting/top-k)
- [ParadeDB External Indexes](https://www.paradedb.com/docs/reference/filtering-and-sorting/filtering/external-indexes)
- [ParadeDB Querying Vectors](https://www.paradedb.com/docs/reference/vector/querying)
- [ParadeDB Chunked Vector Search](https://www.paradedb.com/docs/reference/vector/chunked-search)
- [ParadeDB Vector Tuning](https://www.paradedb.com/docs/reference/vector/tuning)
- [ParadeDB Highlighting](https://www.paradedb.com/docs/reference/full-text/highlight)
- [ParadeDB More Like This](https://www.paradedb.com/docs/reference/full-text/more-like-this)
- [ParadeDB BM25 Scoring](https://www.paradedb.com/docs/reference/full-text/score)
- [ParadeDB Query Parser](https://www.paradedb.com/docs/reference/full-text/query-parser)
- [ParadeDB Aggregates](https://www.paradedb.com/docs/reference/aggregates/overview)
- [ParadeDB Filters Aggregation](https://www.paradedb.com/docs/reference/aggregates/bucket/filters)
- [ParadeDB Hybrid Search / RRF](https://www.paradedb.com/docs/reference/hybrid/rrf)
- [ParadeDB Joins](https://www.paradedb.com/docs/reference/joins/overview)
- [ParadeDB Citus](https://www.paradedb.com/docs/reference/sharding/citus)
- [ParadeDB Reindexing](https://www.paradedb.com/docs/operate/index-maintenance/reindexing)
- [ParadeDB Logical Replication](https://www.paradedb.com/docs/operate/deploy/logical-replication/getting-started)
- [ParadeDB V1 Migration](https://www.paradedb.com/docs/operate/deploy/migrate-v1)
- [ParadeDB 0.28.4 Changelog](https://www.paradedb.com/docs/project/changelog/0.28.4)
- [ParadeDB Schema Modeling](https://www.paradedb.com/docs/start/schema-modeling)
- [ParadeDB Limitations](https://www.paradedb.com/docs/concepts/limitations)
- [SeaORM 2.0.4 on crates.io](https://crates.io/crates/sea-orm)
- [SeaQuery 1.0.2 on crates.io](https://crates.io/crates/sea-query)
- [sea-orm-migration 2.0.4 prelude](https://docs.rs/sea-orm-migration/2.0.4/sea_orm_migration/prelude/)
- [release-plz configuration](https://release-plz.dev/docs/config)

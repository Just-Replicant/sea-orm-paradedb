# Changelog

All notable changes to this workspace are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.2](https://github.com/Just-Replicant/sea-orm-paradedb/compare/sea-orm-paradedb-v0.2.1...sea-orm-paradedb-v0.2.2) - 2026-12-29

### Other

- *(workspace)* hoist crate versions into workspace dependencies
- update Cargo.toml dependencies

## [0.2.2](https://github.com/Just-Replicant/sea-orm-paradedb/compare/sea-orm-paradedb-macros-v0.2.1...sea-orm-paradedb-macros-v0.2.2) - 2026-12-29

### Other

- *(workspace)* hoist crate versions into workspace dependencies

## [0.2.2](https://github.com/Just-Replicant/sea-orm-paradedb/compare/sea-query-paradedb-v0.2.1...sea-query-paradedb-v0.2.2) - 2026-12-29

### Other

- update Cargo.toml dependencies

## [0.2.1](https://github.com/Just-Replicant/sea-orm-paradedb/compare/sea-orm-paradedb-v0.2.0...sea-orm-paradedb-v0.2.1) - 2026-12-29

### Fixed

- *(sea-orm-paradedb)* decode NULL vector quantization fields

### Other

- *(sea-orm-paradedb)* reuse phase 3 index for vector diagnostics

## [0.2.0] - 2026-12-28

### Added
- **Phase 5 — Facets, Vector ANN, Hybrid RRF & Join Pushdown**:
  - Typed `pdb.agg` standalone aggregates (`pdb.agg($1::jsonb)`), `pdb.agg(...) OVER ()` window facets, grouped `pdb.combine_agg(pdb.agg(...)) OVER ()`, `AggregateVisibility` consistency validation, and opt-in aggregate pushdown (`.pdb_all(key)`).
  - Vector distance operators (`<->`, `<=>`, `<#>`), fallible `try_*_distance` helpers, both unfiltered ANN shapes (`UnfilteredAnnShape::NoWhere` and `UnfilteredAnnShape::PdbAll`), outer-query distance threshold wrapper (`vector::filter_distance_threshold`), and `#[paradedb(distance)]` projection.
  - Hybrid Reciprocal Rank Fusion (`hybrid::rrf()` / `Entity::pdb_rrf()` / `execute_rrf`) combining BM25 and vector Top-K CTEs with `SUM("weight")::float8` score output.
  - `JoinPushdown` descriptor, `join::require_limit`, `join::score_sum`, and `join::outer_score_sum` supporting both lexical ParadeDB predicates and ParadeDB 0.28.3 vector distance `ORDER BY` on `INNER` / `SEMI` joins.
  - Phase 5 parity audit (`tests/phase5_parity_audit.rs`), live PG17 Phase 5 tests with `EXPLAIN` pushdown assertions for facets and both unfiltered ANN shapes, and runnable `examples/facets_vector_hybrid.rs` with `ParadeDB Join Scan` assertion.

### Fixed
- Standalone `pdb.agg` now casts the bound JSON parameter to `jsonb` (`pdb.agg($1::jsonb)` / `pdb.agg($1::jsonb, '<visibility>')`), preventing PostgreSQL `function pdb.agg(text) does not exist` errors.
- Hybrid RRF now casts `SUM("weight")::float8` so `f64` / `Option<f64>` callers decode scores cleanly without `NUMERIC` vs `FLOAT8` type mismatches.
- `validate_select_vector_order` now requires explicit `NULLS LAST` (rejecting hand-written `ORDER BY distance ASC` without `NULLS LAST`).
- `ParadeDbSelectExt::pdb_unfiltered_ann` with `UnfilteredAnnShape::NoWhere` now rejects queries that already contain a `WHERE` clause.
- `join::require_limit` and `JoinPushdown::validate_select` now accept vector distance `ORDER BY` on `INNER` and `SEMI` joins per ParadeDB 0.28.3 docs while rejecting vector-only outer/cross joins.
- Hybrid RRF (`hybrid::rrf`) now binds each vector branch's query vector once and reuses that exact `$N` placeholder in both `RANK() OVER (...)` and `ORDER BY ...`, preserving ParadeDB's `TopKScanExecState` on the vector branch instead of falling back to `NormalScanExecState` + `Sort`.
- `ExplainPlan::uses_paradedb_scan()` now recognizes `Custom Scan (ParadeDB Aggregate Scan)` via `uses_paradedb_aggregate_scan()` / `assert_paradedb_aggregate_scan()` (for standalone `pdb.agg` and `pdb.combine_agg`), and adds `top_k_scan_count()`, `uses_normal_scan()`, and `assert_top_k_scan_count(n)` for hybrid Top-K verification.
- `JoinPushdown::validate_select` and `join::require_limit` now properly validate ParadeDB `SEMI` (`IN (SELECT ...)` / `EXISTS (SELECT ...)`) and `ANTI` (`NOT IN (SELECT ...)` / `NOT EXISTS (SELECT ...)`) join shapes alongside explicit `JOIN` clauses, and add `join::semi_in`, `semi_exists`, `anti_not_in`, and `anti_not_exists` helpers.
- `ParadeDbSelectExt::pdb_order_by_distance`, `pdb_order_by_distance_with_tiebreaks`, and `vector::order_by_distance` now require `limit: u64` (`limit == 0` returns `ValidationError::MissingVectorLimit`), ensuring ParadeDB's vector index is used.
- Added SQL `FILTER (WHERE ...)` SeaORM aggregate helpers (`pdb_agg_filtered_as`, `pdb_agg_over_filtered_as`, `pdb_combine_agg_over_filtered_as`) and `Select::pdb_filter_distance_threshold`.
- Live Phase 5 tests now use panic-safe async cleanup (`with_cleanup`) so assertions/panics never leave temporary tables behind, add live coverage for JSON `metadata.color` facets, native `COUNT(*)` + `.pdb_all()` `EXPLAIN`, vector join `ORDER BY`, and `SEMI`/`ANTI` joins, and `examples/facets_vector_hybrid.rs` now `EXPLAIN`s Hybrid RRF Top-K pushdown on both branches.
- `ExplainPlan::assert_top_k_scan_count` now accepts hybrid RRF plans whose outer join seq-scans the source table after both BM25 and vector branches execute with `TopKScanExecState`.

## [0.1.0] - Unreleased

### Added
- **Phase 1 — Workspace, Tokenizers & Index DDL**: Workspace scaffolding (MSRV 1.94, Edition 2024), vendored `api.json5`, `ValidationError`, all 13 ParadeDB tokenizers with token filters and field options, `ParadeDbIndex` DDL (`CREATE INDEX`, `DROP INDEX`, `ALTER INDEX`, `REINDEX`, `CREATE EXTENSION`), synonym table/index DDL, and `ParadeDbSchemaManagerExt` with concurrent helpers.
- **Phase 2 — Lexical Search, Modifiers, Proximity & Synonyms**: Operators (`@@@`, `|||`, `&&&`, `===`, `###`, `##`, `##>`), query builders, RHS modifiers (`fuzzy`, `boost`, `const`, `slop`), validated `BoundRange` casts, `pdb.alias` casts, synonym `pdb.expand` subqueries, and SeaORM `ParadeDbColumnExt` / `ParadeDbEntityExt`.
- **Phase 3 — Scoring, Snippets & Diagnostics**: `pdb.score`, `pdb.explain_score`, `pdb.snippet`, `pdb.snippets`, `pdb.snippet_positions` with quoted `"limit"` / `"offset"`, fuzzy-highlighting rejection, Top-K `LIMIT` enforcement, `ParadeDbSelectExt`, `#[derive(ParadeDbSearchResult)]`, and full `diagnostics` builders and async helpers.
- **Phase 4 — Docs, Parity Audit & 0.1.0 Release Prep**:
  - Dual parity audit (`crates/sea-query-paradedb/tests/phase4_parity_audit.rs`) reconciling every 0.1.0 operator, function, and tokenizer in `api.json5` plus the ParadeDB 0.28.3 SQL function reference. Distance operators and `pdb.agg` / `pdb.combine_agg` stay deferred to 0.2.0.
  - `ExplainPlan` pushdown assertion helpers (`uses_paradedb_base_scan`, `uses_paradedb_join_scan`, `uses_seq_scan`, `assert_paradedb_pushdown`, `assert_top_k_pushdown`, `assert_scores_enabled`) with unit tests and live PG 17 pushdown + partial-index fallback tests.
  - PR CI gates (`rustdoc -D warnings`, per-crate `cargo hack --feature-powerset --depth 2`, publish dry-run checks) and nightly PostgreSQL 15–19 × Rust 1.94/stable matrix workflow (`.github/workflows/nightly.yml`).
  - Compiling rustdoc examples across all public modules, polished READMEs (install, MSRV, TLS policy, BM25 visibility, `mock_items` search), and runnable `examples/mock_items_search.rs`.

### Fixed
- Resolved broken intra-doc link in `sea-orm-paradedb-macros` so `RUSTDOCFLAGS="-D warnings" cargo doc` passes cleanly across the workspace.
- `ParadeDbSearchResult` is exported as both the mapping trait and the derive macro at the crate root and in the prelude.
- `ExplainPlan` helpers match TEXT and JSON `EXPLAIN` output for Base Scan, Seq Scan, Top-K, and `Scores: true`.
- Dual parity matching treats `pdb.term` and `pdb.term_set` as distinct SQL symbols and walks tokenizer plus modifier casts.
- Live Phase 3 coverage asserts `pdb.explain_score` JSON, exercises synonym and vector diagnostics on `pg_search` 0.28.1+, and drops leftover indexes and tables.
- `examples/mock_items_search.rs` runs against ParadeDB when `PARADEDB_TEST_URL` is set.
- The live `pg_search` floor test fails below 0.28.1 only when `PARADEDB_REQUIRE_FLOOR=1`, which CI sets.
- `ExplainPlan` parses `FORMAT JSON` output as JSON, including pretty-printed plans, boolean `Scores`, Top-K, and Seq Scan nodes.
- `ExplainPlan` recognizes ParadeDB `Exec Method: TopKScanExecState` in TEXT and JSON plans, and still accepts the older `Execution` label.
- Dual parity now renders the `pdb.more_like_this` document form and requires snapshot or example coverage for every 0.1.0 symbol.
- README snippets are copy-pasteable, live tests skip `pdb.more_like_this(document)` below `pg_search` 0.28.1 unless `PARADEDB_REQUIRE_FLOOR=1`, and CI records ParadeDB image digests.

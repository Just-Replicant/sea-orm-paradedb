# Changelog

## [0.2.0] - 2026-12-28

### Added
- `ParadeDbSelectExt` Phase 5 helpers: `pdb_agg_as`, `pdb_agg_filtered_as`, `pdb_agg_over_as`, `pdb_agg_over_filtered_as`, `pdb_combine_agg_over_as`, `pdb_combine_agg_over_filtered_as`, `pdb_select_distance`, `pdb_order_by_distance`, `pdb_order_by_distance_with_tiebreaks`, `pdb_filter_distance_threshold`, `pdb_order_by_top_k`, `pdb_unfiltered_ann`, `pdb_join_require_limit`, and `pdb_join_validate`.
- `ExplainPlan::uses_paradedb_aggregate_scan`, `assert_paradedb_aggregate_scan`, `top_k_scan_count`, `uses_normal_scan`, and `assert_top_k_scan_count`.
- `ParadeDbColumnExt` fallible and infallible vector distance helpers (`try_cosine_distance`, `try_l2_distance`, `try_inner_product`, etc.).
- `ParadeDbEntityExt::pdb_rrf` and `hybrid::execute_rrf` for SeaORM hybrid Reciprocal Rank Fusion execution.
- `#[paradedb(distance)]` projection via `ParadeDbSelectExt::pdb_project` and `ParadeDbProjection::distance`.
- Runnable `examples/facets_vector_hybrid.rs` and live PG17 Phase 5 tests covering facets, both unfiltered ANN shapes, outer distance thresholds, hybrid RRF, and `ParadeDB Join Scan`.

### Fixed
- `pdb_agg_as` now binds JSON specs as `jsonb` (`pdb.agg($1::jsonb)`) via `sea-query-paradedb`.
- `execute_rrf` / `Entity::pdb_rrf` now emit `SUM("weight")::float8` so `FromQueryResult` structs with `f64` scores decode cleanly.
- `pdb_unfiltered_ann(UnfilteredAnnShape::NoWhere)` now rejects queries that already have a `WHERE` clause.
- `examples/facets_vector_hybrid.rs` now asserts `ParadeDB Join Scan` in live `EXPLAIN` output, and live Phase 5 tests now assert `EXPLAIN` pushdown for standalone/window facets and both unfiltered ANN shapes with reliable table cleanup.
- `ExplainPlan::assert_top_k_scan_count` now accepts hybrid RRF plans whose outer join seq-scans the source table after both BM25 and vector branches execute with `TopKScanExecState`.

## [0.1.0] - Unreleased

### Added
- Phase 3 `ParadeDbSelectExt` scoring and snippet helpers, async diagnostics, checked Top-K fetch, `ParadeDbCheckedSelect`, `pdb_project`, and optional `ParadeDbSearchResult` derive.
- Phase 2 SeaORM column/entity search extensions, prelude search builders, and a lexical search example.
- Initial facade re-exporting `sea-query-paradedb`, `ParadeDbError`, and `ParadeDbSchemaManagerExt` for SeaORM 2.0 migrations.
- `ensure_pg_search_ready`, `paradedb_index_status`, `drop_invalid_paradedb_indexes`, and synonym table drop helpers.

- `ExplainPlan` pushdown assertion helpers (`uses_paradedb_base_scan`, `uses_paradedb_join_scan`, `uses_seq_scan`, `assert_paradedb_pushdown`, `assert_top_k_pushdown`, `assert_scores_enabled`) and unit + live PG 17 pushdown tests (including partial-index sequential-scan fallback).
- Runnable `examples/mock_items_search.rs` end-to-end example and compiling rustdoc examples across public modules.
- Release-ready README covering install, MSRV 1.94, TLS policy, BM25 visibility, and `mock_items` search.

### Fixed
- Crate root and prelude export `ParadeDbSearchResult` as both the mapping trait and the derive macro.
- `ExplainPlan` helpers recognize TEXT and JSON ParadeDB scans, Seq Scan fallbacks, Top-K execution, and `Scores: true`.
- `ExplainPlan` parses `FORMAT JSON` structurally, including pretty-printed plans and boolean `Scores`.
- `ExplainPlan` recognizes ParadeDB `Exec Method: TopKScanExecState` in TEXT and JSON plans. Live Phase 4 tests also assert JSON Top-K pushdown and `Scores: true`.
- Live tests skip `pdb.more_like_this(document)` below `pg_search` 0.28.1 unless `PARADEDB_REQUIRE_FLOOR=1`.
- README and `tests/readme_quickstart.rs` keep the `mock_items` search snippet compilable.
- Live Phase 3 tests assert `pdb.explain_score` JSON, run synonym/vector diagnostics when `pg_search` meets 0.28.1, and drop leftover objects. Phase 4 live tests also assert JSON `EXPLAIN` pushdown. The floor test fails below 0.28.1 only when `PARADEDB_REQUIRE_FLOOR=1`.
- `examples/mock_items_search.rs` executes the scored search and Top-K `EXPLAIN` assertions when `PARADEDB_TEST_URL` is set.
- Checked SeaORM fetches re-validate ParadeDB `LIMIT`, predicate, and fuzzy-highlighting rules; `pdb_project` maps derive aliases onto score and snippet columns.
- Score ordering now returns `Result` and requires a ParadeDB predicate; snippet aliases must be valid identifiers.
- `pdb.snippet_positions` can be selected as JSON, and layer sizes decode as `f64` values.
- Phase 3 live coverage seeds from `reset_items_table` and skips `pdb.*` diagnostics when `pg_search` is below 0.28.1.
- Entity `pdb_search` uses `table_ref()`, so schema-qualified entities emit `"schema"."table" @@@ query`.
- `pdb_search` accepts synonym `expand_subquery` results.
- Phase 2 live coverage includes `Within`, slop, tokenizer casts, `prox_not`, synonym `@@@` expand, numeric term sets, and `phrase_array`; `EXPLAIN` requires `Custom Scan`; the dedicated search table is dropped afterwards.
- Phase 2 live coverage seeds a dedicated table, matches synonym tokenizers, and checks ParadeDB `EXPLAIN` pushdown.
- Synonym expand now fails closed on an empty query string.
- `runtime` / `runtime-tokio` now actually enable SeaORM Postgres and Tokio instead of inheriting them from workspace defaults.
- Concurrent DDL helpers inspect statement flags instead of SQL prefixes, and vector scalar partitions set `paradedb.vector_allow_scalar_partition`.
- Vector scalar partitions reset `paradedb.vector_allow_scalar_partition` after `CREATE INDEX`, including when the statement fails.

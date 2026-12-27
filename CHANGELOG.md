# Changelog

All notable changes to this workspace are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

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

# Changelog

## [0.1.0] - Unreleased

### Added
- Phase 2 SeaORM column/entity search extensions, prelude search builders, and a lexical search example.
- Initial facade re-exporting `sea-query-paradedb`, `ParadeDbError`, and `ParadeDbSchemaManagerExt` for SeaORM 2.0 migrations.
- `ensure_pg_search_ready`, `paradedb_index_status`, `drop_invalid_paradedb_indexes`, and synonym table drop helpers.

### Fixed
- Entity `pdb_search` uses `table_ref()`, so schema-qualified entities emit `"schema"."table" @@@ query`.
- `pdb_search` accepts synonym `expand_subquery` results.
- Phase 2 live coverage includes `Within`, slop, tokenizer casts, `prox_not`, synonym `@@@` expand, numeric term sets, and `phrase_array`; `EXPLAIN` requires `Custom Scan`; the dedicated search table is dropped afterwards.
- Phase 2 live coverage seeds a dedicated table, matches synonym tokenizers, and checks ParadeDB `EXPLAIN` pushdown.
- Synonym expand now fails closed on an empty query string.
- `runtime` / `runtime-tokio` now actually enable SeaORM Postgres and Tokio instead of inheriting them from workspace defaults.
- Concurrent DDL helpers inspect statement flags instead of SQL prefixes, and vector scalar partitions set `paradedb.vector_allow_scalar_partition`.
- Vector scalar partitions reset `paradedb.vector_allow_scalar_partition` after `CREATE INDEX`, including when the statement fails.

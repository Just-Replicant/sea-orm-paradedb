# Changelog

## [0.1.0] - Unreleased

### Added
- Initial facade re-exporting `sea-query-paradedb`, `ParadeDbError`, and `ParadeDbSchemaManagerExt` for SeaORM 2.0 migrations.
- `ensure_pg_search_ready`, `paradedb_index_status`, `drop_invalid_paradedb_indexes`, and synonym table drop helpers.

### Fixed
- `runtime` / `runtime-tokio` now actually enable SeaORM Postgres and Tokio instead of inheriting them from workspace defaults.
- Concurrent DDL helpers inspect statement flags instead of SQL prefixes, and vector scalar partitions set `paradedb.vector_allow_scalar_partition`.
- Vector scalar partitions reset `paradedb.vector_allow_scalar_partition` after `CREATE INDEX`, including when the statement fails.

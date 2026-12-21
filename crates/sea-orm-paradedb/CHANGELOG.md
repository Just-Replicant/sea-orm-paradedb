# Changelog

## [0.1.0] - Unreleased

### Added
- Initial facade re-exporting `sea-query-paradedb`, `ParadeDbError`, and `ParadeDbSchemaManagerExt` for SeaORM 2.0 migrations.

### Fixed
- `runtime` / `runtime-tokio` now actually enable SeaORM Postgres and Tokio instead of inheriting them from workspace defaults.
- Concurrent DDL helpers inspect statement flags instead of SQL prefixes, and vector scalar partitions set `paradedb.vector_allow_scalar_partition`.

# Changelog

## [Unreleased]

### Added
- Phase 1: Workspace scaffolding, vendored `api.json5`, `ValidationError`, all 13 tokenizers with token filters and field options, `ParadeDbIndex` DDL (`CREATE INDEX`, `DROP INDEX`, `ALTER INDEX`, `REINDEX`, `CREATE EXTENSION`), synonym table/index DDL, and `ParadeDbSchemaManagerExt`.
- Tokenizer-specific options (`remove_emojis`, `chinese_convert`, Lindera `keep_whitespace` / `nfkc` / `reading_form`), `pdb.alias` expression fields, and PR CI with live ParadeDB PG 17 coverage.
- `pg_search` version-floor helpers, synonym table drop DDL, invalid-index cleanup, and `indisvalid` / `indisready` / `indislive` status checks.
- `partition_by` column lists, `VectorField::pgvector_col`, rustdoc examples, and crate examples.

### Fixed
- `search_tokenizer` now renders ParadeDB's unquoted option form (`simple(stemmer=english)`).
- Partial-index `WHERE` rendering fails closed instead of dropping the predicate.
- Isolated `sea-query-paradedb` tests enable SeaQuery `derive`.
- Concurrent DDL helpers inspect `is_concurrent()` instead of SQL prefixes.
- Vector scalar partitions reset `paradedb.vector_allow_scalar_partition` after `CREATE INDEX`.
- `layer_sizes`, `background_layer_sizes`, and `mutable_segment_rows` are validated before rendering.

# Changelog

## [0.1.0] - Unreleased

### Added
- Initial `ValidationError`, all 13 ParadeDB tokenizers, token filters, field options, index DDL (`CREATE INDEX`, `DROP INDEX`, `ALTER INDEX`, `REINDEX`), extension DDL, and synonym table/index DDL.
- Tokenizer-specific options, `pdb.alias` expression fields, 32-column index validation, and vector scalar-partition checks.
- `partition_by` column lists, `VectorField::pgvector_col`, synonym table drop DDL, and `pg_search` version-floor helpers.

### Fixed
- `search_tokenizer` renders unquoted ParadeDB option arguments.
- Partial-index `WHERE` rendering returns `ValidationError` when the predicate cannot be rendered.
- `layer_sizes`, `background_layer_sizes`, and `mutable_segment_rows` reject invalid values.

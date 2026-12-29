# Changelog

## [0.3.0] - 2026-12-29

### Added
- Initial public release of `sea-orm-1-paradedb` targeting SeaORM 1.1 and SeaQuery 0.32.
- Shared validation, tokenizers, `pdb.json_dynamic`, GUCs, Citus, logical replication, and V1 SQL rewrite helpers via `sea-query-paradedb` (`sea-query-0-32` feature).
- `SimpleExpr`-based lexical operators (`@@@`, `|||`, `&&&`, `===`, `###`, `##`, `##>`), scoring (`ScoreVisibility`), snippets, facets, vector distances, hybrid RRF, and `ParadeDbSchemaManagerExt` migrations.

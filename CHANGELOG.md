# Changelog

## [Unreleased]

### Added
- Phase 3: BM25 scoring, score explanation, highlighting snippets, `ParadeDbSelectExt`, diagnostics helpers, and `#[derive(ParadeDbSearchResult)]`.
- Phase 2: lexical operators, query builders, RHS modifiers, proximity, More Like This, synonym expand, bound PostgreSQL ranges, and typed `pdb.match` tokenizer JSON.
- Phase 1: Workspace scaffolding, vendored `api.json5`, `ValidationError`, all 13 tokenizers with token filters and field options, `ParadeDbIndex` DDL (`CREATE INDEX`, `DROP INDEX`, `ALTER INDEX`, `REINDEX`, `CREATE EXTENSION`), synonym table/index DDL, and `ParadeDbSchemaManagerExt`.
- Tokenizer-specific options (`remove_emojis`, `chinese_convert`, Lindera `keep_whitespace` / `nfkc` / `reading_form`), `pdb.alias` expression fields, and PR CI with live ParadeDB PG 17 coverage.
- `pg_search` version-floor helpers, synonym table drop DDL, invalid-index cleanup, and `indisvalid` / `indisready` / `indislive` status checks.
- `partition_by` column lists, `VectorField::pgvector_col`, rustdoc examples, and crate examples.

### Fixed
- Phase 3 fuzzy highlighting inspects only `pdb.parse` / `pdb.parse_with_field` arguments, SQL validators ignore comments, SeaORM scored fetches fail closed through checked helpers, and `pdb_project` selects `ParadeDbSearchResult` aliases.
- Phase 3 highlighting rejects bound `pdb.parse` fuzzy text, score ordering requires a ParadeDB predicate, result aliases are validated, and snippet positions decode through JSON.
- `EXPLAIN` helpers reject `BUFFERS` without `ANALYZE`, nested `EXPLAIN`, and multi-statement input.
- Layer-size diagnostics decode `numeric[]` through JSON.
- Phase 3 live tests reuse the seeded search table instead of inserting duplicate primary keys.
- `RangeTermRelation` docs now match ParadeDB: `Contains` means the query range contains the indexed range, and `Within` means the indexed range contains the query range.
- `search::range` and `search::range_term` now take a validated `BoundRange` and emit typed casts. Untyped `pdb.range($1)` helpers moved to `range_expr` / `range_term_expr`.
- `expand_subquery` returns `PdbQuery`, and `PdbQuery` accepts a raw `Expr`, so `pdb_search` can take a synonym expand subquery.
- `table_search` and entity `pdb_search` accept schema-qualified tables.
- Proximity term builders reject empty or whitespace-only terms.
- Phase 2 live tests cover `Within`, slop, tokenizer casts, `prox_not`, synonym `@@@` expand, numeric term sets, and `phrase_array`, require `Custom Scan` in `EXPLAIN`, and drop the dedicated search table afterwards.
- `::pdb.boost` now accepts ParadeDB's documented `-2048..=2048` range, including zero and negative factors.
- `ParseOptions.max_length` can lower the 512-character parse cap and can no longer raise it.
- Regex, phrase-prefix, and proximity regex builders reject empty or oversized patterns and zero expansion limits.
- `MatchOptions.tokenizer` takes a typed `Tokenizer` and renders ParadeDB match JSON.
- Phase 2 live tests seed a dedicated table, match synonym tokenizers to the searched field, and assert ParadeDB `EXPLAIN` pushdown.
- `pdb.range_term` renders the allowlisted relation as a SQL literal so PostgreSQL can coerce it to the range-relation enum.
- `pdb.more_like_this(document)` casts the bound JSON as `text` and rejects `fields`, matching ParadeDB's document overload.
- Bound ranges reject invalid calendar dates, empty exclusive ranges, and malformed timestamps.
- Match, phrase, fuzzy-term, and synonym expand builders reject empty query text.
- `search_tokenizer` now renders ParadeDB's unquoted option form (`simple(stemmer=english)`).
- Partial-index `WHERE` rendering fails closed instead of dropping the predicate.
- Isolated `sea-query-paradedb` tests enable SeaQuery `derive`.
- Concurrent DDL helpers inspect `is_concurrent()` instead of SQL prefixes.
- Vector scalar partitions reset `paradedb.vector_allow_scalar_partition` after `CREATE INDEX`.
- `layer_sizes`, `background_layer_sizes`, and `mutable_segment_rows` are validated before rendering.

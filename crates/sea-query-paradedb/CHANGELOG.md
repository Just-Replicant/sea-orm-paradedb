# Changelog

## [0.2.0] - 2026-12-28

### Added
- Typed `agg` module: `pdb.agg($1::jsonb)` standalone aggregates, `pdb.agg(...) OVER ()` window facets, `pdb.combine_agg`, and `AggregateVisibility` consistency validation.
- `vector` module: distance operators (`<->`, `<=>`, `<#>`), fallible `try_*_distance` helpers, `UnfilteredAnnShape` (`NoWhere` / `PdbAll`), `filter_distance_threshold`, `select_has_where`, `select_has_vector_order`, and strict `ASC NULLS LAST` `ORDER BY` validation.
- `hybrid` module: CTE-based Reciprocal Rank Fusion (`RrfQuery` / `RrfBranch`) with `SUM("weight")::float8` score output.
- `join` module: `JoinPushdown`, `require_limit`, `score_sum`, `score_weighted`, `score_weighted_sum`, and outer-join `COALESCE` score helpers supporting lexical predicates and ParadeDB 0.28.3 vector distance `ORDER BY` on `INNER` / `SEMI` joins.
- Phase 5 parity audit (`tests/phase5_parity_audit.rs`) achieving full coverage of all ParadeDB 0.28.3 operators (including distance operators) and aggregate functions.

### Fixed
- Standalone `AggExpr::try_into_expr` now emits `pdb.agg($1::jsonb)` and `pdb.agg($1::jsonb, '<visibility>')` instead of binding untyped `text`.
- `RrfQuery::build` now emits `SUM("weight")::float8` so `sqlx` / SeaORM callers decoding `f64` do not fail on PostgreSQL `NUMERIC`.
- `validate_select_vector_order` now requires explicit `NULLS LAST`.
- `join::require_limit` and `JoinPushdown::validate_select` now accept vector distance `ORDER BY` on `INNER` / `SEMI` joins per ParadeDB 0.28.3 docs and reject vector-only outer/cross joins.

## [0.1.0] - Unreleased

### Added
- Phase 3 scoring, snippet, and diagnostics SQL builders, select validators, and snippet-position JSON decoding.
- Phase 2 lexical query builders, modifiers, proximity, synonym expand, `BoundRange` helpers, and `Tokenizer::to_match_json`.
- Initial `ValidationError`, all 13 ParadeDB tokenizers, token filters, field options, index DDL (`CREATE INDEX`, `DROP INDEX`, `ALTER INDEX`, `REINDEX`), extension DDL, and synonym table/index DDL.
- Tokenizer-specific options, `pdb.alias` expression fields, 32-column index validation, and vector scalar-partition checks.
- `partition_by` column lists, `VectorField::pgvector_col`, synonym table drop DDL, and `pg_search` version-floor helpers.

- Dual parity audit (`tests/phase4_parity_audit.rs`) verifying every 0.1.0 operator, function, and type in vendored `api.json5` and walking the ParadeDB 0.28.3 SQL function and view reference. Distance operators and aggregate functions were subsequently shipped in 0.2.0.
- Compiling rustdoc examples across `lib`, `expr`, `search`, `proximity`, `range`, and `diagnostics`.

### Fixed
- Dual parity audit matches exact SQL symbols, walks the ParadeDB 0.28.3 function reference, and checks tokenizer plus modifier casts.
- Dual parity renders the `pdb.more_like_this` document form and requires snapshot or example coverage for every 0.1.0 symbol.
- README quick-start SQL is compiled by `tests/readme_quickstart.rs`.
- Compiling rustdoc examples now cover tokenizers, `PdbQuery`, index DDL, scoring, version checks, and validation errors.
- Fuzzy highlighting detection inspects only `pdb.parse` / `pdb.parse_with_field` arguments, ignores SQL comments, and treats phrase slop as non-fuzzy.
- `EXPLAIN` SQL rejects `BUFFERS` without `ANALYZE`, already-explained statements, and multi-statement input.
- Layer-size queries return JSON so callers can decode `numeric[]` without driver-specific array types.
- `RangeTermRelation` docs now match ParadeDB `Contains` / `Within` semantics.
- `search::range` and `search::range_term` take `BoundRange` and emit typed range casts.
- `expand_subquery` returns `PdbQuery` so it can be passed to `pdb_search`.
- `table_search` renders schema-qualified table references.
- Proximity term builders reject empty or whitespace-only terms.
- Boost validation follows ParadeDB's `-2048..=2048` range.
- Parse `max_length` cannot exceed 512; regex and expansion limits fail closed.
- `pdb.range_term` renders the relation as an allowlisted SQL literal.
- `pdb.more_like_this(document)` casts JSON as `text` and rejects `fields`.
- `BoundRange` validates calendar dates, timestamps, decimal strings, and empty exclusive ranges.
- Match, phrase, fuzzy-term, and `pdb.expand` builders reject empty query text.
- `search_tokenizer` renders unquoted ParadeDB option arguments.
- Partial-index `WHERE` rendering returns `ValidationError` when the predicate cannot be rendered.
- `layer_sizes`, `background_layer_sizes`, and `mutable_segment_rows` reject invalid values.

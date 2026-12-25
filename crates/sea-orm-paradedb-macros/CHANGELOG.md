# Changelog

## [0.1.0] - Unreleased

### Added
- Initial crate scaffolding for later search-result derive macros.
- `#[derive(ParadeDbSearchResult)]` maps `score`, `explain_score`, `snippet`, `snippets`, `snippet_positions`, and `distance` fields.

### Fixed
- Derive docs point callers at `ParadeDbSelectExt::pdb_project` so generated aliases are selected automatically. Distance remains a 0.2.0 placeholder.

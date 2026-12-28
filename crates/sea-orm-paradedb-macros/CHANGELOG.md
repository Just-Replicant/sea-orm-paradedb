# Changelog

## [0.2.0] - Unreleased

### Changed
- Bumped workspace version to `0.2.0`. `#[paradedb(distance)]` is now actively supported via `ParadeDbSelectExt::pdb_project` and `ParadeDbProjection::distance`.

## [0.1.0] - Unreleased

### Added
- Initial crate scaffolding for later search-result derive macros.
- `#[derive(ParadeDbSearchResult)]` maps `score`, `explain_score`, `snippet`, `snippets`, `snippet_positions`, and `distance` fields.

### Fixed
- Fixed broken intra-doc link in `derive_paradedb_search_result` rustdoc so `RUSTDOCFLAGS="-D warnings" cargo doc` succeeds.
- Derive docs point callers at `ParadeDbSelectExt::pdb_project` so generated aliases are selected automatically. Distance remains a 0.2.0 placeholder.
- Derive docs describe the shared `ParadeDbSearchResult` name and point at the compiling parent-crate example.
- README tells callers to enable the parent crate `macros` feature and marks the derive snippet as an illustration that compiles on `sea-orm-paradedb`.

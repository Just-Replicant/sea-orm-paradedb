# sea-orm-paradedb-macros

Procedural macros for [`sea-orm-paradedb`](https://docs.rs/sea-orm-paradedb).

Enable the macros through `sea-orm-paradedb` with the `macros` feature.

```rust
use sea_orm::FromQueryResult;
use sea_orm_paradedb::ParadeDbSearchResult;

#[derive(Clone, Debug, FromQueryResult, ParadeDbSearchResult)]
struct ItemHit {
    id: i32,
    #[paradedb(score)]
    score: f32,
    #[paradedb(snippet)]
    snippet: Option<String>,
}
```

Supported field attributes are `score`, `explain_score`, `snippet`, `snippets`, `snippet_positions`, and `distance`.

Use `ParadeDbSelectExt::pdb_project::<ItemHit>(...)` to add the matching `pdb.score` / snippet columns. Distance projection is reserved for 0.2.0 and is rejected by `pdb_project` in this release.

# sea-orm-paradedb-macros

Procedural macros for [`sea-orm-paradedb`](https://docs.rs/sea-orm-paradedb).

Enable the macros through `sea-orm-paradedb` with the `macros` feature. `ParadeDbSearchResult` is both the derive macro and the mapping trait on the parent crate. Depend on `sea-orm-paradedb`, not this crate directly:

```toml
[dependencies]
sea-orm = { version = "2.0", features = ["sqlx-postgres", "runtime-tokio-rustls"] }
sea-orm-paradedb = { version = "0.2", features = ["macros"] }
```

```rust,ignore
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

The compiling example lives on [`sea_orm_paradedb::search_result`](https://docs.rs/sea-orm-paradedb/latest/sea_orm_paradedb/search_result/). This proc-macro crate cannot depend on `sea-orm-paradedb`.

Supported field attributes are `score`, `explain_score`, `snippet`, `snippets`, `snippet_positions`, and `distance`.

Use `ParadeDbSelectExt::pdb_project::<ItemHit>(...)` to add the matching `pdb.score`, snippet, or `distance` columns (supplying the distance expression via `ParadeDbProjection::distance(...)`; combining `distance` with `score` or `explain_score` is rejected).

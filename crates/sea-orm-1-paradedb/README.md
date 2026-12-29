# sea-orm-1-paradedb

ParadeDB (`pg_search` 0.28.4+) full-text search, scoring, snippets, facets, vector search, hybrid RRF, and index migrations for **SeaORM 1.1** and **SeaQuery 0.32**.

For SeaORM 2.0 / SeaQuery 1.0, use [`sea-orm-paradedb`](https://crates.io/crates/sea-orm-paradedb).

## Installation

```toml
[dependencies]
sea-orm-1-paradedb = "0.3.0"
```

TLS stays with your application (enable `sqlx-postgres` TLS features on `sea-orm` or `sqlx` directly).

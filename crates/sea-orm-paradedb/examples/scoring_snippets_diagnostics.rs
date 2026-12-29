//! Demonstrates Phase 3 BM25 scoring, highlighting snippets, `ParadeDbSelectExt`, and diagnostics SQL.

use sea_orm::entity::prelude::*;
use sea_orm::{DbBackend, QueryFilter, QuerySelect, QueryTrait};
use sea_orm_paradedb::diagnostics::{
    self, ExplainOptions, VerifyAllIndexesOptions, VerifyIndexOptions,
};
use sea_orm_paradedb::prelude::*;

mod mock_items {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "mock_items")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub description: String,
        pub rating: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

fn main() {
    let stmt = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
        .pdb_select_score(
            mock_items::Column::Id,
            "score",
            sea_orm_paradedb::search::ScoreVisibility::PrivateIndex,
        )
        .unwrap()
        .pdb_snippet_as(
            mock_items::Column::Description,
            "snippet",
            SnippetOptions::default()
                .start_tag("<mark>")
                .end_tag("</mark>")
                .max_num_chars(120),
        )
        .unwrap()
        .pdb_order_by_score_desc_with_tiebreak(mock_items::Column::Id, mock_items::Column::Id, 10)
        .unwrap()
        .pdb_limit(10)
        .unwrap()
        .build(DbBackend::Postgres);

    println!("Search SQL:\n{}\n", stmt.sql);

    let explain = sea_query_paradedb::diagnostics::explain_sql(
        &stmt.sql,
        ExplainOptions::default().analyze(true).buffers(true),
    )
    .unwrap();
    println!("EXPLAIN SQL:\n{explain}\n");

    let verify = sea_query_paradedb::diagnostics::verify_index_query(
        "search_idx",
        VerifyIndexOptions::default()
            .heapallindexed(true)
            .sample_rate(0.1),
    )
    .unwrap();
    println!("Verify Index SQL:\n{}\n", verify.sql);

    let verify_all = sea_query_paradedb::diagnostics::verify_all_indexes_query(
        VerifyAllIndexesOptions::default().schema_pattern("public"),
    )
    .unwrap();
    println!("Verify All SQL:\n{}", verify_all.sql);

    // Async diagnostic functions are available under `diagnostics::*` (e.g. `diagnostics::version_info(&db)`).
    let _ = diagnostics::FN_VERSION_INFO;
}

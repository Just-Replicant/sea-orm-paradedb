#![cfg(feature = "macros")]

use sea_orm::entity::prelude::*;
use sea_orm::{DbBackend, FromQueryResult, QueryFilter, QuerySelect, QueryTrait};
use sea_orm_paradedb::ParadeDbSearchResult as DeriveParadeDbSearchResult;
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search_result::ParadeDbSearchResult;

#[derive(Clone, Debug, FromQueryResult, DeriveParadeDbSearchResult)]
struct ItemHit {
    id: i32,
    description: String,
    #[paradedb(score)]
    score: f32,
    #[paradedb(snippet)]
    snippet: Option<String>,
    #[paradedb(snippets)]
    snippets: Option<Vec<String>>,
    #[paradedb(snippet_positions)]
    positions: Option<serde_json::Value>,
    #[paradedb(explain_score)]
    explanation: Option<serde_json::Value>,
}

#[test]
fn parade_db_search_result_derive_exposes_projection_aliases() {
    assert_eq!(ItemHit::pdb_score_alias(), Some("score"));
    assert_eq!(ItemHit::pdb_snippet_alias(), Some("snippet"));
    assert_eq!(ItemHit::pdb_snippets_alias(), Some("snippets"));
    assert_eq!(ItemHit::pdb_snippet_positions_alias(), Some("positions"));
    assert_eq!(ItemHit::pdb_explain_score_alias(), Some("explanation"));
    assert_eq!(ItemHit::pdb_distance_alias(), None);
    let _ = std::any::type_name::<ItemHit>();
    let hit = ItemHit {
        id: 1,
        description: "shoes".into(),
        score: 1.0,
        snippet: None,
        snippets: None,
        positions: None,
        explanation: None,
    };
    assert_eq!(hit.id, 1);
    assert_eq!(hit.description, "shoes");
    assert_eq!(hit.score, 1.0);
    assert!(hit.snippet.is_none());
    assert!(hit.snippets.is_none());
    assert!(hit.positions.is_none());
    assert!(hit.explanation.is_none());
}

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

#[derive(Clone, Debug, FromQueryResult, DeriveParadeDbSearchResult)]
struct DistanceHit {
    id: i32,
    #[paradedb(distance)]
    distance: f32,
}

#[test]
fn pdb_project_selects_search_result_aliases() {
    let stmt = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
        .pdb_project::<ItemHit>(
            mock_items::Column::Id,
            mock_items::Column::Description,
            ParadeDbProjection::default()
                .snippet(
                    SnippetOptions::default()
                        .start_tag("<mark>")
                        .end_tag("</mark>"),
                )
                .snippets(SnippetsOptions::default().limit(2))
                .snippet_positions(SnippetPositionsOptions::default().limit(2)),
        )
        .unwrap()
        .pdb_limit(5)
        .unwrap()
        .build(DbBackend::Postgres);

    assert!(
        stmt.sql
            .contains(r#"pdb.score("mock_items"."id") AS "score""#)
    );
    assert!(
        stmt.sql
            .contains(r#"pdb.explain_score("mock_items"."id") AS "explanation""#)
    );
    assert!(stmt.sql.contains(r#"AS "snippet""#));
    assert!(stmt.sql.contains(r#"AS "snippets""#));
    assert!(
        stmt.sql
            .contains(r#"to_jsonb(pdb.snippet_positions("mock_items"."description""#)
    );
    assert!(stmt.sql.contains(r#"AS "positions""#));

    let err = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
        .pdb_project::<DistanceHit>(
            mock_items::Column::Id,
            mock_items::Column::Description,
            ParadeDbProjection::default(),
        )
        .unwrap_err();
    assert_eq!(
        err,
        ValidationError::UnsupportedSearchProjection("distance")
    );
    let hit = DistanceHit {
        id: 1,
        distance: 0.25,
    };
    assert_eq!(hit.id, 1);
    assert_eq!(hit.distance, 0.25);
}

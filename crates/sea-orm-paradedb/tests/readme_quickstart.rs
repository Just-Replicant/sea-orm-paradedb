#![cfg(feature = "macros")]

use sea_orm::{DatabaseConnection, EntityTrait, FromQueryResult, QueryFilter};
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::tokenizer::{SimpleOptions, Tokenizer};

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

#[allow(dead_code)]
#[derive(Clone, Debug, FromQueryResult, ParadeDbSearchResult)]
struct MockItemHit {
    id: i32,
    description: String,
    #[paradedb(score)]
    score: f32,
    #[paradedb(snippet)]
    snippet: Option<String>,
}

#[allow(dead_code)]
async fn search_mock_items(
    db: &DatabaseConnection,
) -> Result<Vec<MockItemHit>, Box<dyn std::error::Error>> {
    let ddl = ParadeDbIndex::create("mock_items_search_idx")
        .on("mock_items")
        .key("id")
        .field(
            ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .field(ParadeDbField::col("rating"))
        .build_sql()?;
    assert!(ddl.contains("USING paradedb"));

    let rating = BoundRange::int4(RangeLimit::Inclusive(4), RangeLimit::Inclusive(5))?;
    let select = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
        .filter(mock_items::Column::Rating.pdb_search(range(rating)))
        .pdb_project::<MockItemHit>(
            mock_items::Column::Id,
            mock_items::Column::Description,
            ParadeDbProjection::default().snippet(
                SnippetOptions::default()
                    .start_tag("<mark>")
                    .end_tag("</mark>")
                    .max_num_chars(120),
            ),
        )?
        .pdb_order_by_score_desc_with_tiebreak(mock_items::Column::Id, mock_items::Column::Id, 10)?
        .pdb_limit(10)?;

    Ok(select.pdb_into_model_checked(db).await?)
}

#[test]
fn readme_quickstart_builds_index_and_search_sql() {
    let ddl = ParadeDbIndex::create("mock_items_search_idx")
        .on("mock_items")
        .key("id")
        .field(
            ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .field(ParadeDbField::col("rating"))
        .build_sql()
        .unwrap();
    assert!(ddl.contains("USING paradedb"));
    assert_eq!(MockItemHit::pdb_score_alias(), Some("score"));
    assert_eq!(MockItemHit::pdb_snippet_alias(), Some("snippet"));
}

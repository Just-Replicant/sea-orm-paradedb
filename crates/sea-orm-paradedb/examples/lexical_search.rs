//! Demonstrates Phase 2 lexical search, modifiers, proximity, More Like This, and synonym expansion.

use sea_orm::entity::prelude::*;
use sea_orm::{DbBackend, QueryFilter, QueryOrder, QueryTrait};
use sea_orm_paradedb::prelude::*;

mod mock_items {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "mock_items")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub description: String,
        pub category: String,
        pub rating: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

mod shop_synonyms {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "shop_synonyms")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub rule: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

fn main() -> Result<(), ValidationError> {
    let fuzzy_match = mock_items::Column::Description
        .pdb_alias("description_simple")?
        .pdb_match_any(fuzzy("runing shose", 2)?.pdb_boost(2.0)?);

    let prox = ProximityExpr::term("sleek")?.within_ordered(1, ProximityExpr::term("shoes")?);
    let syn = expand_subquery(
        "sneakers",
        shop_synonyms::Column::Rule,
        shop_synonyms::Entity,
    )?;
    let rating_range = mock_items::Column::Rating.pdb_search(range(BoundRange::int4(
        RangeLimit::Inclusive(4),
        RangeLimit::Inclusive(5),
    )?));

    let stmt = mock_items::Entity::find()
        .filter(fuzzy_match)
        .filter(mock_items::Column::Description.pdb_search(prox))
        .filter(mock_items::Column::Description.pdb_match_any(syn))
        .filter(rating_range)
        .order_by_asc(mock_items::Column::Id)
        .build(DbBackend::Postgres);

    println!("{}", stmt.sql);
    Ok(())
}

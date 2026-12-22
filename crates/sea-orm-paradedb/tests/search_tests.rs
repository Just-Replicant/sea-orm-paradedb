use insta::assert_snapshot;
use sea_orm::entity::prelude::*;
use sea_orm::{Condition, DbBackend, QueryFilter, QueryOrder, QueryTrait};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search;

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

mod shop_items {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(schema_name = "shop", table_name = "mock_items")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub description: String,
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

#[test]
fn sea_orm_column_ext_lexical_queries() {
    let stmt = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
        .filter(mock_items::Column::Category.pdb_term("footwear"))
        .filter(mock_items::Column::Rating.gte(4))
        .order_by_asc(mock_items::Column::Id)
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."category", "mock_items"."rating" FROM "mock_items" WHERE ("mock_items"."description" ||| $1) AND ("mock_items"."category" === $2) AND "mock_items"."rating" >= $3 ORDER BY "mock_items"."id" ASC"#
    );
}

#[test]
fn sea_orm_modifiers_alias_and_term_set() {
    let aliased = mock_items::Column::Description
        .pdb_alias("description_simple")
        .unwrap()
        .pdb_match_all(search::fuzzy("runing shose", 2).unwrap());

    let stmt = mock_items::Entity::find()
        .filter(
            Condition::any()
                .add(aliased)
                .add(mock_items::Column::Category.pdb_term_set(["footwear", "apparel"]))
                .add(mock_items::Column::Description.pdb_phrase(search::slop("shoes running", 2))),
        )
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."category", "mock_items"."rating" FROM "mock_items" WHERE ("mock_items"."description"::pdb.alias('description_simple') &&& $1::pdb.fuzzy(2)) OR ("mock_items"."category" @@@ pdb.term_set($2)) OR ("mock_items"."description" ### $3::pdb.slop(2))"#
    );
}

#[test]
fn sea_orm_entity_table_search_and_proximity() {
    let parse_q = search::parse(
        "description:(sleek shoes) AND rating:>3",
        ParseOptions::default().conjunction_mode(true),
    )
    .unwrap();

    let stmt = mock_items::Entity::find()
        .filter(mock_items::Entity::pdb_search(parse_q.clone()))
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."category", "mock_items"."rating" FROM "mock_items" WHERE "mock_items" @@@ pdb.parse($1, conjunction_mode => $2)"#
    );

    let stmt = shop_items::Entity::find()
        .filter(shop_items::Entity::pdb_search(parse_q))
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description" FROM "shop"."mock_items" WHERE "shop"."mock_items" @@@ pdb.parse($1, conjunction_mode => $2)"#
    );

    let prox = ProximityExpr::term("sleek")
        .unwrap()
        .within_ordered(1, ProximityExpr::term("shoes").unwrap());
    let stmt = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_search(prox))
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."category", "mock_items"."rating" FROM "mock_items" WHERE "mock_items"."description" @@@ ($1 ##> $2 ##> $3)"#
    );
}

#[test]
fn sea_orm_more_like_this_and_synonym_expand() {
    let mlt = mock_items::Column::Id
        .pdb_more_like_this_id(
            3_i32,
            MoreLikeThisOptions::default().fields(["description"]),
        )
        .unwrap();
    let stmt = mock_items::Entity::find()
        .filter(mlt)
        .order_by_asc(mock_items::Column::Id)
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."category", "mock_items"."rating" FROM "mock_items" WHERE "mock_items"."id" @@@ pdb.more_like_this($1, fields => $2) ORDER BY "mock_items"."id" ASC"#
    );

    // Reference synonym match shape from the architecture plan
    let expanded = search::expand_subquery(
        "sneakers",
        shop_synonyms::Column::Rule,
        shop_synonyms::Entity,
    )
    .unwrap();
    let stmt = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any(expanded.clone()))
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."category", "mock_items"."rating" FROM "mock_items" WHERE "mock_items"."description" ||| (SELECT pdb.expand($1, "rule") FROM "shop_synonyms")"#
    );

    let stmt = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_search(expanded))
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."category", "mock_items"."rating" FROM "mock_items" WHERE "mock_items"."description" @@@ (SELECT pdb.expand($1, "rule") FROM "shop_synonyms")"#
    );
}

#[test]
fn sea_orm_bound_range_search() {
    let stmt = mock_items::Entity::find()
        .filter(mock_items::Column::Rating.pdb_search(range(
            BoundRange::int4(RangeLimit::Inclusive(4), RangeLimit::Inclusive(5)).unwrap(),
        )))
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."category", "mock_items"."rating" FROM "mock_items" WHERE "mock_items"."rating" @@@ pdb.range($1::int4range)"#
    );
}

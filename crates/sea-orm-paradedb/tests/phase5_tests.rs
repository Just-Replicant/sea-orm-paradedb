use sea_orm::{
    ColumnTrait, DatabaseBackend, DbBackend, EntityTrait, FromQueryResult, MockDatabase,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, QueryTrait,
};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search;
use sea_orm_paradedb::vector;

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
        pub in_stock: bool,
        pub embedding: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[test]
fn sea_orm_window_facets_and_combine_agg() {
    let select = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .filter(mock_items::Column::Category.pdb_term("electronics"))
        .pdb_agg_over_as(
            Agg::filter_all(),
            AggregateVisibility::Transaction,
            "total_count",
        )
        .unwrap()
        .pdb_agg_over_as(
            Agg::terms("category").size(10),
            AggregateVisibility::Transaction,
            "category_facets",
        )
        .unwrap()
        .pdb_agg_over_as(
            Agg::terms("metadata.color").size(10),
            AggregateVisibility::Transaction,
            "color_facets",
        )
        .unwrap()
        .order_by_desc(mock_items::Column::Rating)
        .order_by_asc(mock_items::Column::Id)
        .pdb_limit(10)
        .unwrap();

    let sql = select.build(DbBackend::Postgres).sql;
    assert!(sql.contains("pdb.agg("), "sql={sql}");
    assert!(sql.contains("OVER () AS \"total_count\""), "sql={sql}");
    assert!(sql.contains("metadata.color"), "sql={sql}");

    // Mixed visibility rejected
    let mixed_err = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .filter(mock_items::Column::Category.pdb_term("electronics"))
        .pdb_agg_over_as(Agg::filter_all(), AggregateVisibility::Transaction, "c1")
        .unwrap()
        .pdb_agg_over_as(Agg::terms("category"), AggregateVisibility::Raw, "c2")
        .unwrap_err();
    assert!(matches!(
        mixed_err,
        ValidationError::MixedAggregateVisibility { .. }
    ));

    // Grouped combine_agg rejects filter agg and accepts value_count
    let filter_err = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::InStock)
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .group_by(mock_items::Column::InStock)
        .pdb_combine_agg_over_as(Agg::filter_all(), AggregateVisibility::Transaction, "total")
        .unwrap_err();
    assert_eq!(filter_err, ValidationError::CombineAggRejectsFilter);

    let grouped = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::InStock)
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .group_by(mock_items::Column::InStock)
        .pdb_combine_agg_over_as(
            Agg::value_count("id"),
            AggregateVisibility::Transaction,
            "total",
        )
        .unwrap();
    let grouped_sql = grouped.build(DbBackend::Postgres).sql;
    assert!(
        grouped_sql.contains("pdb.combine_agg(pdb.agg("),
        "grouped_sql={grouped_sql}"
    );
}

#[tokio::test]
async fn opt_in_native_aggregate_pushdown_uses_pdb_all_only_when_requested() {
    let plain_sql = mock_items::Entity::find()
        .filter(mock_items::Column::Rating.gte(4))
        .build(DbBackend::Postgres)
        .sql;
    assert!(
        !plain_sql.contains("pdb.all()"),
        "ordinary SeaORM query must not add pdb.all()"
    );

    let pushed_sql = mock_items::Entity::find()
        .filter(mock_items::Column::Rating.gte(4))
        .pdb_all(mock_items::Column::Id)
        .build(DbBackend::Postgres)
        .sql;
    assert!(
        pushed_sql.contains("@@@ pdb.all()"),
        "pushed_sql={pushed_sql}"
    );

    let db = MockDatabase::new(DatabaseBackend::Postgres)
        .append_query_results([vec![std::collections::BTreeMap::from([(
            String::from("num_items"),
            sea_orm::Value::BigInt(Some(7)),
        )])]])
        .into_connection();
    let count = mock_items::Entity::find()
        .filter(mock_items::Column::Rating.gte(4))
        .pdb_all(mock_items::Column::Id)
        .count(&db)
        .await
        .unwrap();
    assert_eq!(count, 7);
}

#[test]
fn sea_orm_vector_search_unfiltered_ann_and_score_rejection() {
    let q = vec![0.1_f32, 0.2, 0.3];
    let filtered = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .filter(mock_items::Column::Category.pdb_term("footwear"))
        .pdb_select_distance(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            q.clone(),
            "distance",
        )
        .unwrap()
        .pdb_order_by_distance_with_tiebreaks(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            q.clone(),
            [mock_items::Column::Id],
        )
        .unwrap()
        .pdb_limit(10)
        .unwrap();

    let sql = filtered.build(DbBackend::Postgres).sql;
    assert!(sql.contains("<=>"), "sql={sql}");
    assert!(sql.contains("ASC NULLS LAST"), "sql={sql}");
    assert!(sql.contains("LIMIT"), "sql={sql}");

    // Both unfiltered ANN shapes
    let ann_a = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .pdb_unfiltered_ann(
            mock_items::Column::Embedding,
            VectorMetric::L2,
            q.clone(),
            mock_items::Column::Id,
            UnfilteredAnnShape::NoWhere,
            5,
        )
        .unwrap();
    assert!(!ann_a.build(DbBackend::Postgres).sql.contains("WHERE"));

    let ann_b = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .pdb_unfiltered_ann(
            mock_items::Column::Embedding,
            VectorMetric::InnerProduct,
            q.clone(),
            mock_items::Column::Id,
            UnfilteredAnnShape::PdbAll,
            5,
        )
        .unwrap();
    assert!(
        ann_b
            .build(DbBackend::Postgres)
            .sql
            .contains("@@@ pdb.all()")
    );

    // Mixing score + vector rejected
    let err = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_select_score(mock_items::Column::Id, "score")
        .unwrap()
        .pdb_order_by_distance(mock_items::Column::Embedding, VectorMetric::Cosine, q)
        .unwrap_err();
    assert_eq!(err, ValidationError::ScoreAndVectorOrderUnsupported);

    // Direct column extension distance helper
    let dist_expr = mock_items::Column::Embedding.cosine_distance(vec![1.0_f32, 0.0]);
    let inner = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .expr_as(dist_expr.clone(), "distance")
        .order_by_with_nulls(
            dist_expr,
            sea_orm::Order::Asc,
            sea_query::NullOrdering::Last,
        )
        .limit(20)
        .into_query();
    let outer = vector::filter_distance_threshold(inner, "distance", 0.25, true).unwrap();
    let (outer_sql, _) = outer.build(sea_query::PostgresQueryBuilder);
    assert!(outer_sql.contains("<= $"), "outer_sql={outer_sql}");
}

#[cfg(feature = "macros")]
#[test]
fn derive_search_result_projects_distance_and_rejects_score_plus_distance() {
    #[derive(Debug, FromQueryResult, ParadeDbSearchResult)]
    #[allow(dead_code)]
    struct VectorHit {
        id: i32,
        #[paradedb(distance)]
        distance: f64,
    }

    let dist = mock_items::Column::Embedding.cosine_distance(vec![0.1_f32, 0.2]);
    let select = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .pdb_project::<VectorHit>(
            mock_items::Column::Id,
            mock_items::Column::Description,
            ParadeDbProjection::default().distance(dist.clone()),
        )
        .unwrap()
        .order_by_with_nulls(dist, sea_orm::Order::Asc, sea_query::NullOrdering::Last)
        .pdb_limit(5)
        .unwrap();
    let sql = select.build(DbBackend::Postgres).sql;
    assert!(sql.contains("<=>"), "sql={sql}");
    assert!(sql.contains("AS \"distance\""), "sql={sql}");

    #[derive(Debug, FromQueryResult, ParadeDbSearchResult)]
    #[allow(dead_code)]
    struct MixedHit {
        id: i32,
        #[paradedb(score)]
        score: f32,
        #[paradedb(distance)]
        distance: f64,
    }

    let err = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_project::<MixedHit>(
            mock_items::Column::Id,
            mock_items::Column::Description,
            ParadeDbProjection::default()
                .distance(mock_items::Column::Embedding.cosine_distance(vec![0.1_f32, 0.2])),
        )
        .unwrap_err();
    assert_eq!(err, ValidationError::ScoreAndVectorOrderUnsupported);
}

#[tokio::test]
async fn hybrid_rrf_executes_against_mock_database() {
    #[derive(Debug, PartialEq, FromQueryResult)]
    struct HybridHit {
        id: i32,
        description: String,
        score: f64,
    }

    let db = MockDatabase::new(DatabaseBackend::Postgres)
        .append_query_results([vec![std::collections::BTreeMap::from([
            (String::from("id"), sea_orm::Value::Int(Some(1))),
            (
                String::from("description"),
                sea_orm::Value::String(Some("Running shoes".into())),
            ),
            (String::from("score"), sea_orm::Value::Double(Some(0.0254))),
        ])]])
        .into_connection();

    let builder = mock_items::Entity::pdb_rrf()
        .key(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .k(60)
        .text(
            RrfBranch::bm25()
                .match_any(mock_items::Column::Description, "running shoes")
                .tiebreak(mock_items::Column::Id)
                .limit(100)
                .weight(1.0),
        )
        .vector(
            RrfBranch::cosine(mock_items::Column::Embedding, vec![0.1_f32, 0.2, 0.3])
                .filter(mock_items::Column::Id.pdb_search(search::all()))
                .tiebreak(mock_items::Column::Id)
                .limit(100)
                .weight(0.7),
        )
        .limit(10);

    let hits: Vec<HybridHit> = execute_rrf(&db, builder).await.unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, 1);
    assert_eq!(hits[0].description, "Running shoes");
}

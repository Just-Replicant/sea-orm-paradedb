use sea_orm::{
    ColumnTrait, DatabaseBackend, DbBackend, EntityTrait, FromQueryResult, MockDatabase,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect, QueryTrait,
};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search;
use sea_orm_paradedb::vector;
use sea_query::ExprTrait;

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
            10,
        )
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
        .pdb_select_score(
            mock_items::Column::Id,
            "score",
            sea_orm_paradedb::search::ScoreVisibility::PrivateIndex,
        )
        .unwrap()
        .pdb_order_by_distance(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            q,
            mock_items::Column::Id,
            10,
        )
        .unwrap_err();
    assert_eq!(err, ValidationError::ScoreAndVectorOrderUnsupported);

    // Direct column extension distance helper
    let dist_expr = mock_items::Column::Embedding
        .try_cosine_distance(vec![1.0_f32, 0.0])
        .unwrap();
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
    assert!(
        outer_sql.contains("ORDER BY \"pdb_vector_candidates\".\"distance\" ASC"),
        "outer_sql={outer_sql}"
    );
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

#[test]
fn window_facets_require_paradedb_predicate_or_pdb_all() {
    let err = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .pdb_agg_over_as(
            Agg::terms("category").size(10),
            AggregateVisibility::Transaction,
            "category_facets",
        )
        .unwrap_err();
    assert_eq!(
        err,
        ValidationError::MissingParadeDbPredicate {
            context: "pdb.agg / window facets",
        }
    );

    let err_combine = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::InStock)
        .group_by(mock_items::Column::InStock)
        .pdb_combine_agg_over_as(
            Agg::value_count("id"),
            AggregateVisibility::Transaction,
            "total",
        )
        .unwrap_err();
    assert_eq!(
        err_combine,
        ValidationError::MissingParadeDbPredicate {
            context: "pdb.agg / window facets",
        }
    );

    // Succeeds when .pdb_all(key) is present
    let ok = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .pdb_all(mock_items::Column::Id)
        .pdb_agg_over_as(
            Agg::terms("category").size(10),
            AggregateVisibility::Transaction,
            "category_facets",
        )
        .unwrap();
    let sql = ok.build(DbBackend::Postgres).sql;
    assert!(sql.contains("@@@ pdb.all()"), "sql={sql}");
    assert!(sql.contains("OVER () AS \"category_facets\""), "sql={sql}");
}

#[test]
fn sea_orm_field_top_k_keys_and_where_distance_validation() {
    // pdb_order_by_top_k allows up to 3 columns and rejects 4
    let ok = mock_items::Entity::find()
        .filter(mock_items::Column::Category.pdb_term("electronics"))
        .pdb_order_by_top_k([
            (mock_items::Column::Rating, sea_orm::Order::Desc),
            (mock_items::Column::InStock, sea_orm::Order::Desc),
            (mock_items::Column::Id, sea_orm::Order::Asc),
        ])
        .unwrap()
        .pdb_limit(10)
        .unwrap();
    assert!(ok.build(DbBackend::Postgres).sql.contains("ORDER BY"));

    let too_many = mock_items::Entity::find()
        .filter(mock_items::Column::Category.pdb_term("electronics"))
        .pdb_order_by_top_k([
            (mock_items::Column::Rating, sea_orm::Order::Desc),
            (mock_items::Column::InStock, sea_orm::Order::Desc),
            (mock_items::Column::Category, sea_orm::Order::Asc),
            (mock_items::Column::Id, sea_orm::Order::Asc),
        ])
        .unwrap_err();
    assert_eq!(
        too_many,
        ValidationError::TooManyTopKOrderKeys { count: 4, max: 3 }
    );

    // Also caught by pdb_limit / pdb_require_limit even when using SeaORM order_by directly
    let too_many_direct = mock_items::Entity::find()
        .filter(mock_items::Column::Category.pdb_term("electronics"))
        .order_by_desc(mock_items::Column::Rating)
        .order_by_desc(mock_items::Column::InStock)
        .order_by_asc(mock_items::Column::Category)
        .order_by_asc(mock_items::Column::Id)
        .pdb_limit(10)
        .unwrap_err();
    assert_eq!(
        too_many_direct,
        ValidationError::TooManyTopKOrderKeys { count: 4, max: 3 }
    );

    // WHERE distance < threshold is rejected by pdb_order_by_distance and pdb_limit
    let dist = mock_items::Column::Embedding
        .try_cosine_distance(vec![0.1_f32, 0.2])
        .unwrap();
    let where_dist_err = mock_items::Entity::find()
        .filter(dist.lt(0.5))
        .pdb_order_by_distance(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            vec![0.1_f32, 0.2],
            mock_items::Column::Id,
            10,
        )
        .unwrap_err();
    assert_eq!(
        where_dist_err,
        ValidationError::WhereVectorDistanceUnsupported
    );

    // Empty tiebreakers rejected on pdb_order_by_distance_with_tiebreaks
    let no_tb_err = mock_items::Entity::find()
        .pdb_order_by_distance_with_tiebreaks(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            vec![0.1_f32, 0.2],
            std::iter::empty::<mock_items::Column>(),
            10,
        )
        .unwrap_err();
    assert!(matches!(no_tb_err, ValidationError::InvalidVectorOrder(_)));
}

#[test]
fn sea_orm_join_require_limit_enforces_join_and_predicate() {
    // Plain find() without JOIN fails
    let no_join = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .limit(10)
        .pdb_join_require_limit()
        .unwrap_err();
    assert!(matches!(no_join, ValidationError::InvalidJoinConfig(_)));
}

#[test]
fn unfiltered_ann_shape_a_rejects_existing_where_clause() {
    let q = vec![0.1_f32, 0.2, 0.3];
    let err = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .filter(mock_items::Column::InStock.eq(true))
        .pdb_unfiltered_ann(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            q,
            mock_items::Column::Id,
            UnfilteredAnnShape::NoWhere,
            10,
        )
        .unwrap_err();
    assert!(
        matches!(err, ValidationError::InvalidVectorOrder(_)),
        "expected InvalidVectorOrder when WHERE already exists on Shape A, got {err:?}"
    );
}

#[test]
fn standalone_pdb_agg_as_casts_param_to_jsonb_and_rrf_casts_score_to_float8() {
    let agg_sel = mock_items::Entity::find()
        .select_only()
        .pdb_all(mock_items::Column::Id)
        .pdb_agg_as(
            Agg::terms("category").size(5),
            AggregateVisibility::Transaction,
            "facets",
        )
        .unwrap();
    let agg_sql = agg_sel.build(DbBackend::Postgres).sql;
    assert!(
        agg_sql.contains("pdb.agg($1::jsonb)"),
        "standalone pdb_agg_as must cast JSON parameter to jsonb: {agg_sql}"
    );

    let (rrf_sql, _) = mock_items::Entity::pdb_rrf()
        .key(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .text(
            RrfBranch::bm25()
                .match_any(mock_items::Column::Description, "shoes")
                .tiebreak(mock_items::Column::Id)
                .limit(10),
        )
        .vector(
            RrfBranch::cosine(mock_items::Column::Embedding, vec![0.1_f32, 0.2])
                .tiebreak(mock_items::Column::Id)
                .limit(10),
        )
        .limit(5)
        .build_sql()
        .unwrap();
    assert!(
        rrf_sql.contains("SUM(\"weight\")::float8 AS \"score\""),
        "hybrid RRF must cast fused score to float8: {rrf_sql}"
    );
}

#[test]
fn sea_orm_pdb_order_by_distance_requires_limit_and_threshold_helper() {
    let q = vec![0.1_f32, 0.2, 0.3];
    // limit == 0 is rejected
    let zero_err = mock_items::Entity::find()
        .pdb_all(mock_items::Column::Id)
        .pdb_order_by_distance(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            q.clone(),
            mock_items::Column::Id,
            0,
        )
        .unwrap_err();
    assert_eq!(zero_err, ValidationError::MissingVectorLimit);

    // Non-zero limit applies ORDER BY ... ASC NULLS LAST and LIMIT directly,
    // and chains cleanly into pdb_filter_distance_threshold
    let outer = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .pdb_select_distance(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            q.clone(),
            "distance",
        )
        .unwrap()
        .pdb_all(mock_items::Column::Id)
        .pdb_order_by_distance(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            q,
            mock_items::Column::Id,
            20,
        )
        .unwrap()
        .pdb_filter_distance_threshold("distance", 0.35, true)
        .unwrap();

    let (sql, _) = outer.build(sea_query::PostgresQueryBuilder);
    assert!(sql.contains("ASC NULLS LAST"), "sql={sql}");
    assert!(sql.contains("LIMIT"), "sql={sql}");
    assert!(sql.contains("pdb_vector_candidates"), "sql={sql}");
    assert!(
        sql.contains("<="),
        "inclusive threshold must emit <=: {sql}"
    );
}

#[test]
fn sea_orm_pdb_agg_filtered_helpers_emit_sql_filter_clauses() {
    use sea_query::Expr;

    // 1. Standalone filtered pdb.agg
    let standalone = mock_items::Entity::find()
        .select_only()
        .pdb_all(mock_items::Column::Id)
        .pdb_agg_filtered_as(
            Agg::terms("category").size(10),
            AggregateVisibility::Transaction,
            Expr::col(mock_items::Column::InStock).eq(true),
            "in_stock_categories",
        )
        .unwrap();
    let sql_s = standalone.build(DbBackend::Postgres).sql;
    assert!(sql_s.contains("pdb.agg("), "sql={sql_s}");
    assert!(sql_s.contains("FILTER (WHERE"), "sql={sql_s}");
    assert!(sql_s.contains(r#"AS "in_stock_categories""#), "sql={sql_s}");

    // 2. Window facet filtered pdb.agg(...) FILTER (WHERE ...) OVER ()
    let windowed = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .pdb_all(mock_items::Column::Id)
        .pdb_agg_over_filtered_as(
            Agg::avg("rating"),
            AggregateVisibility::Transaction,
            Expr::col(mock_items::Column::InStock).eq(true),
            "in_stock_avg_rating",
        )
        .unwrap()
        .pdb_limit(5)
        .unwrap();
    let sql_w = windowed.build(DbBackend::Postgres).sql;
    assert!(sql_w.contains("FILTER (WHERE"), "sql={sql_w}");
    assert!(sql_w.contains("OVER ()"), "sql={sql_w}");

    // 3. Grouped combine_agg with inner and outer SQL FILTER clauses
    let grouped = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Category)
        .pdb_all(mock_items::Column::Id)
        .group_by(mock_items::Column::Category)
        .pdb_combine_agg_over_filtered_as(
            Agg::value_count("id"),
            AggregateVisibility::Transaction,
            Some(Expr::col(mock_items::Column::InStock).eq(true)),
            Some(Expr::col(mock_items::Column::Rating).gte(3)),
            "filtered_total",
        )
        .unwrap();
    let sql_g = grouped.build(DbBackend::Postgres).sql;
    assert!(sql_g.contains("pdb.combine_agg("), "sql={sql_g}");
    assert_eq!(
        sql_g.matches("FILTER (WHERE").count(),
        2,
        "expected both inner and outer FILTER clauses: {sql_g}"
    );
    assert!(sql_g.contains("OVER ()"), "sql={sql_g}");
}

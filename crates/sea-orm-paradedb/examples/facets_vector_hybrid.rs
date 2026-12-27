//! End-to-end Phase 5 example: window facets, grouped `combine_agg`, vector ANN search,
//! outer-query distance thresholds, hybrid Reciprocal Rank Fusion (RRF), and join pushdown.

use sea_orm::{
    ColumnTrait, DbBackend, EntityTrait, QueryFilter, QueryOrder, QuerySelect, QueryTrait,
};
use sea_orm_paradedb::join::{self, JoinPushdown, JoinScoreOrder, JoinType};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search;
use sea_orm_paradedb::vector;
use sea_query::{Alias, Expr, ExprTrait, PostgresQueryBuilder, Query};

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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Window facets with shared visibility
    let faceted = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .filter(mock_items::Column::Category.pdb_term("electronics"))
        .pdb_agg_over_as(
            Agg::filter_all(),
            AggregateVisibility::Transaction,
            "total_count",
        )?
        .pdb_agg_over_as(
            Agg::terms("category").size(10),
            AggregateVisibility::Transaction,
            "category_facets",
        )?
        .order_by_desc(mock_items::Column::Rating)
        .order_by_asc(mock_items::Column::Id)
        .pdb_limit(10)?;
    println!(
        "=== FACETS ===\n{}\n",
        faceted.build(DbBackend::Postgres).sql
    );

    // 2. Grouped cross-group facet with pdb.combine_agg
    let grouped = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::InStock)
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .group_by(mock_items::Column::InStock)
        .pdb_combine_agg_over_as(
            Agg::value_count("id"),
            AggregateVisibility::Transaction,
            "total",
        )?;
    println!(
        "=== GROUPED COMBINE_AGG ===\n{}\n",
        grouped.build(DbBackend::Postgres).sql
    );

    // 3. Vector ANN + outer-query distance threshold
    let query_vec = vec![0.1_f32, 0.2, 0.3, 0.4];
    let dist = mock_items::Column::Embedding.cosine_distance(query_vec.clone());
    let inner = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .expr_as(dist.clone(), "distance")
        .filter(mock_items::Column::Category.pdb_term("footwear"))
        .order_by_with_nulls(dist, sea_orm::Order::Asc, sea_query::NullOrdering::Last)
        .order_by_asc(mock_items::Column::Id)
        .limit(50)
        .into_query();
    let thresholded = vector::filter_distance_threshold(inner, "distance", 0.3, false)?;
    let (vec_sql, _) = thresholded.build(PostgresQueryBuilder);
    println!("=== VECTOR + THRESHOLD ===\n{vec_sql}\n");

    // 4. Hybrid Reciprocal Rank Fusion (RRF)
    let (rrf_sql, _) = mock_items::Entity::pdb_rrf()
        .key(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .shared_filter(mock_items::Column::InStock.eq(true))
        .k(60)
        .text(
            RrfBranch::bm25()
                .match_any(mock_items::Column::Description, "running shoes")
                .tiebreak(mock_items::Column::Id)
                .limit(100)
                .weight(1.0),
        )
        .vector(
            RrfBranch::cosine(mock_items::Column::Embedding, query_vec)
                .filter(mock_items::Column::Id.pdb_search(search::all()))
                .tiebreak(mock_items::Column::Id)
                .limit(100)
                .weight(0.7),
        )
        .limit(10)
        .build_sql()?;
    println!("=== HYBRID RRF ===\n{rrf_sql}\n");

    // 5. JoinPushdown with outer-join COALESCE score sum
    let combined = join::outer_score_sum(
        (Alias::new("mock_items"), Alias::new("id")),
        (Alias::new("brands"), Alias::new("id")),
    );
    let mut join_q = Query::select();
    join_q
        .column((Alias::new("mock_items"), Alias::new("id")))
        .expr_as(combined.clone(), Alias::new("score"))
        .from(Alias::new("mock_items"))
        .left_join(
            Alias::new("brands"),
            Expr::col((Alias::new("mock_items"), Alias::new("brand_id")))
                .equals((Alias::new("brands"), Alias::new("id"))),
        )
        .order_by_expr(combined, sea_query::Order::Desc)
        .limit(10);
    let jp = JoinPushdown::new()
        .table("mock_items")
        .table("brands")
        .join_type(JoinType::Left)
        .join_key("mock_items", "brand_id", "brands", "id")
        .score_order(JoinScoreOrder {
            terms: vec![
                ("mock_items".into(), "id".into(), 1.0),
                ("brands".into(), "id".into(), 1.0),
            ],
            outer_coalesce: true,
        })
        .limit(10);
    jp.validate_select(&join_q)?;
    let (join_sql, _) = join_q.build(PostgresQueryBuilder);
    println!("=== JOIN PUSHDOWN ===\n{join_sql}");

    Ok(())
}

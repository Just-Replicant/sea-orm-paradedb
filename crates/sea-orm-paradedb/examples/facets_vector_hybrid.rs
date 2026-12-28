//! End-to-end Phase 5 example: window facets, grouped `combine_agg`, vector ANN search,
//! outer-query distance thresholds, hybrid Reciprocal Rank Fusion (RRF), and join pushdown.
//!
//! Without `PARADEDB_TEST_URL` this example prints SQL only. Set `PARADEDB_TEST_URL` to
//! create the fixture tables, run every Phase 5 query against live ParadeDB, and verify
//! RRF fusion ranking and `EXPLAIN` pushdown:
//!
//! ```sh
//! cargo run -p sea-orm-paradedb --example facets_vector_hybrid --all-features
//! PARADEDB_TEST_URL=postgres://postgres:postgres@127.0.0.1:5432/postgres \
//!   cargo run -p sea-orm-paradedb --example facets_vector_hybrid --all-features
//! ```

use sea_orm::{
    ColumnTrait, ConnectOptions, ConnectionTrait, Database, DbBackend, EntityTrait,
    FromQueryResult, QueryFilter, QueryOrder, QuerySelect, QueryTrait, Statement,
};
use sea_orm_migration::SchemaManager;
use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex, VectorField, VectorMetric};
use sea_orm_paradedb::join::{self, JoinPushdown, JoinScoreOrder, JoinType};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search;
use sea_orm_paradedb::tokenizer::{LiteralOptions, SimpleOptions, Tokenizer};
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
        pub brand_id: i32,
        pub embedding: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Debug, FromQueryResult)]
struct HybridHit {
    id: i32,
    description: String,
    score: f64,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Window facets with shared visibility (requires ParadeDB predicate or .pdb_all(key))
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

    // 3. Vector ANN + outer-query distance threshold (using fallible try_cosine_distance)
    let query_vec = vec![1.0_f32, 0.2, 0.1, 0.0];
    let dist = mock_items::Column::Embedding.try_cosine_distance(query_vec.clone())?;
    let thresholded = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .expr_as(dist, "distance")
        .pdb_all(mock_items::Column::Id)
        .pdb_order_by_distance(
            mock_items::Column::Embedding,
            VectorMetric::Cosine,
            query_vec.clone(),
            mock_items::Column::Id,
            20,
        )?
        .pdb_filter_distance_threshold("distance", 0.35, false)?;
    let (vec_sql, _) = thresholded.build(PostgresQueryBuilder);
    println!("=== VECTOR ANN + OUTER THRESHOLD ===\n{vec_sql}\n");

    // 4. Hybrid Reciprocal Rank Fusion (RRF) with numeric weights (1.0 / (60 + "rank"))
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
            RrfBranch::cosine(mock_items::Column::Embedding, query_vec.clone())
                .filter(mock_items::Column::Id.pdb_search(search::all()))
                .tiebreak(mock_items::Column::Id)
                .limit(100)
                .weight(0.7),
        )
        .limit(10)
        .build_sql()?;
    println!("=== HYBRID RRF ===\n{rrf_sql}\n");

    // 5. Executable JoinPushdown: INNER JOIN with ParadeDB predicates on BOTH scored tables.
    //
    // Every table passed to `pdb.score(...)` must have its own ParadeDB search predicate
    // (otherwise ParadeDB rejects the query with "`pdb.score` must be evaluated by a
    // ParadeDB scan"). INNER JOIN with predicates on both tables produces `ParadeDB Join Scan`.
    // A LEFT JOIN with predicates on both tables and `join::outer_score_sum(...)` also runs,
    // though on pg_search 0.28.x it may fall back to a PostgreSQL hash join.
    let combined = join::score_sum(
        (Alias::new("mock_items"), Alias::new("id")),
        (Alias::new("brands"), Alias::new("id")),
    );
    let mut join_q = Query::select();
    join_q
        .column((Alias::new("mock_items"), Alias::new("id")))
        .expr_as(combined.clone(), Alias::new("score"))
        .from(Alias::new("mock_items"))
        .inner_join(
            Alias::new("brands"),
            Expr::col((Alias::new("mock_items"), Alias::new("brand_id")))
                .equals((Alias::new("brands"), Alias::new("id"))),
        )
        .and_where(
            Expr::col((Alias::new("mock_items"), Alias::new("description")))
                .pdb_match_any("running shoes"),
        )
        .and_where(Expr::col((Alias::new("brands"), Alias::new("name"))).pdb_match_any("acme"))
        .order_by_expr(combined, sea_query::Order::Desc)
        .order_by(
            (Alias::new("mock_items"), Alias::new("id")),
            sea_query::Order::Asc,
        )
        .limit(10);
    let jp = JoinPushdown::new()
        .table("mock_items")
        .table("brands")
        .join_type(JoinType::Inner)
        .join_key("mock_items", "brand_id", "brands", "id")
        .score_order(JoinScoreOrder {
            terms: vec![
                ("mock_items".into(), "id".into(), 1.0),
                ("brands".into(), "id".into(), 1.0),
            ],
            outer_coalesce: false,
        })
        .limit(10);
    jp.validate_select(&join_q)?;
    let (join_sql, _) = join_q.build(PostgresQueryBuilder);
    println!("=== JOIN PUSHDOWN (INNER JOIN) ===\n{join_sql}\n");

    let Ok(url) = std::env::var("PARADEDB_TEST_URL") else {
        println!(
            "Set PARADEDB_TEST_URL to execute these Phase 5 queries against live ParadeDB and verify EXPLAIN pushdown."
        );
        return Ok(());
    };

    let mut options = ConnectOptions::new(url);
    options.max_connections(2);
    let db = Database::connect(options).await?;
    let manager = SchemaManager::new(&db);
    manager.create_pg_search_extension().await?;

    db.execute_unprepared("DROP TABLE IF EXISTS p5_example_items CASCADE")
        .await?;
    db.execute_unprepared("DROP TABLE IF EXISTS p5_example_brands CASCADE")
        .await?;
    db.execute_unprepared(
        "CREATE TABLE p5_example_brands (
            id SERIAL PRIMARY KEY,
            name TEXT NOT NULL
        )",
    )
    .await?;
    db.execute_unprepared(
        "CREATE TABLE p5_example_items (
            id SERIAL PRIMARY KEY,
            description TEXT NOT NULL,
            category TEXT NOT NULL,
            rating INTEGER NOT NULL,
            in_stock BOOLEAN NOT NULL,
            brand_id INTEGER NOT NULL,
            embedding pdb.vector(4) NOT NULL
        )",
    )
    .await?;
    db.execute_unprepared(
        "INSERT INTO p5_example_brands (name) VALUES
            ('Acme Athletics'),
            ('KeyCorp')",
    )
    .await?;
    db.execute_unprepared(
        "INSERT INTO p5_example_items (description, category, rating, in_stock, brand_id, embedding) VALUES
            ('Ergonomic metal keyboard', 'electronics', 4, true, 2, '[1.0, 0.2, 0.1, 0.0]'),
            ('Sleek running shoes', 'footwear', 5, true, 1, '[0.95, 0.25, 0.15, 0.0]'),
            ('Cotton travel socks', 'footwear', 3, true, 1, '[0.1, 0.9, 0.2, 0.0]')",
    )
    .await?;

    manager
        .create_paradedb_index(
            ParadeDbIndex::create("p5_example_brands_idx")
                .on("p5_example_brands")
                .key("id")
                .field(
                    ParadeDbField::col("name")
                        .with_tokenizer(Tokenizer::simple(SimpleOptions::default())),
                ),
        )
        .await?;
    manager
        .create_paradedb_index(
            ParadeDbIndex::create("p5_example_items_idx")
                .on("p5_example_items")
                .key("id")
                .field(
                    ParadeDbField::col("description")
                        .with_tokenizer(Tokenizer::simple(SimpleOptions::default())),
                )
                .field(
                    ParadeDbField::col("category")
                        .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
                )
                .field(ParadeDbField::col("rating"))
                .field(ParadeDbField::col("in_stock"))
                .field(ParadeDbField::col("brand_id"))
                .vector(VectorField::col("embedding", VectorMetric::Cosine)),
        )
        .await?;

    let live_res: Result<(), Box<dyn std::error::Error>> = async {
        // Run Hybrid RRF live, confirm "Sleek running shoes" ranks first, and EXPLAIN Top-K on both branches
        let make_live_rrf = || {
            sea_orm_paradedb::hybrid::rrf()
                .from(Alias::new("p5_example_items"))
                .key(Alias::new("id"))
                .column(Alias::new("description"))
                .shared_filter(Expr::col(Alias::new("in_stock")).eq(true))
                .k(60)
                .text(
                    RrfBranch::bm25()
                        .match_any(Alias::new("description"), "running shoes")
                        .tiebreak(Alias::new("id"))
                        .limit(10)
                        .weight(1.0),
                )
                .vector(
                    RrfBranch::cosine(Alias::new("embedding"), query_vec.clone())
                        .tiebreak(Alias::new("id"))
                        .limit(10)
                        .weight(0.7),
                )
                .limit(5)
        };
        let hits: Vec<HybridHit> = execute_rrf(&db, make_live_rrf()).await?;
        if hits.first().map(|h| h.description.as_str()) != Some("Sleek running shoes") {
            return Err(format!("expected Sleek running shoes first in RRF, got {hits:?}").into());
        }
        println!(
            "Live RRF top hit: id={} description={:?} score={:.6}",
            hits[0].id, hits[0].description, hits[0].score
        );

        let (live_rrf_sql, live_rrf_vals) = make_live_rrf().build_sql()?;
        let rrf_plan = diagnostics::explain_with(
            &db,
            Statement::from_sql_and_values(DbBackend::Postgres, live_rrf_sql, live_rrf_vals),
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await?;
        println!("Live Hybrid RRF EXPLAIN:\n{}", rrf_plan.text());
        rrf_plan
            .assert_top_k_scan_count(2)
            .map_err(|e| format!("Hybrid RRF Top-K EXPLAIN failed: {e}"))?;

        // Run INNER JOIN live and verify ParadeDB Join Scan in EXPLAIN
        let live_combined = join::score_sum(
            (Alias::new("p5_example_items"), Alias::new("id")),
            (Alias::new("p5_example_brands"), Alias::new("id")),
        );
        let mut live_join = Query::select();
        live_join
            .column((Alias::new("p5_example_items"), Alias::new("id")))
            .expr_as(live_combined.clone(), Alias::new("score"))
            .from(Alias::new("p5_example_items"))
            .inner_join(
                Alias::new("p5_example_brands"),
                Expr::col((Alias::new("p5_example_items"), Alias::new("brand_id")))
                    .equals((Alias::new("p5_example_brands"), Alias::new("id"))),
            )
            .and_where(
                Expr::col((Alias::new("p5_example_items"), Alias::new("description")))
                    .pdb_match_any("running shoes"),
            )
            .and_where(
                Expr::col((Alias::new("p5_example_brands"), Alias::new("name")))
                    .pdb_match_any("acme"),
            )
            .order_by_expr(live_combined, sea_query::Order::Desc)
            .order_by(
                (Alias::new("p5_example_items"), Alias::new("id")),
                sea_query::Order::Asc,
            )
            .limit(5);
        let (live_join_sql, live_join_vals) = live_join.build(PostgresQueryBuilder);
        let stmt =
            Statement::from_sql_and_values(DbBackend::Postgres, live_join_sql, live_join_vals);
        let rows = db.query_all_raw(stmt.clone()).await?;
        if rows.is_empty() {
            return Err("expected at least one row from live INNER JOIN".into());
        }
        let join_plan = diagnostics::explain_with(
            &db,
            stmt,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await?;
        println!("Live INNER JOIN EXPLAIN:\n{}", join_plan.text());

        if !join_plan.uses_paradedb_join_scan() {
            return Err(format!(
                "expected ParadeDB Join Scan in live INNER JOIN EXPLAIN:\n{}",
                join_plan.text()
            )
            .into());
        }
        Ok(())
    }
    .await;

    let _ = db
        .execute_unprepared("DROP TABLE IF EXISTS p5_example_items CASCADE")
        .await;
    let _ = db
        .execute_unprepared("DROP TABLE IF EXISTS p5_example_brands CASCADE")
        .await;
    live_res
}

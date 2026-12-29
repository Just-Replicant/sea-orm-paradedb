//! End-to-end 0.1.0 `mock_items` search example covering index DDL, lexical search,
//! BM25 scoring, snippets, `#[derive(ParadeDbSearchResult)]`, and `EXPLAIN` pushdown.
//!
//! Without `PARADEDB_TEST_URL` the example prints SQL only. Set that variable to
//! create the fixture, run the scored search, and assert ParadeDB pushdown:
//!
//! ```sh
//! cargo run -p sea-orm-paradedb --example mock_items_search --all-features
//! PARADEDB_TEST_URL=postgres://db:db@127.0.0.1:5432/sea_orm_paradedb_test \
//!   cargo run -p sea-orm-paradedb --example mock_items_search --all-features
//! ```

use sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DbBackend, EntityTrait, FromQueryResult,
    QueryFilter, QueryTrait,
};
use sea_orm_migration::SchemaManager;
use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_orm_paradedb::migration::ParadeDbSchemaManagerExt;
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::tokenizer::{SimpleOptions, Tokenizer};

mod mock_items {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "mock_items_example")]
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

#[derive(Clone, Debug, FromQueryResult, ParadeDbSearchResult)]
struct MockItemHit {
    id: i32,
    description: String,
    #[paradedb(score)]
    score: f32,
    #[paradedb(snippet)]
    snippet: Option<String>,
}

fn index_builder() -> ParadeDbIndexCreateStatement {
    ParadeDbIndex::create("mock_items_example_idx")
        .on("mock_items_example")
        .key("id")
        .field(
            ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .field(ParadeDbField::col("category"))
        .field(ParadeDbField::col("rating"))
}

fn search_select() -> Result<sea_orm::Select<mock_items::Entity>, Box<dyn std::error::Error>> {
    let rating_range = BoundRange::int4(RangeLimit::Inclusive(4), RangeLimit::Inclusive(5))?;
    let projection = ParadeDbProjection::default().snippet(
        SnippetOptions::default()
            .start_tag("<mark>")
            .end_tag("</mark>")
            .max_num_chars(120),
    );

    Ok(mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
        .filter(mock_items::Column::Rating.pdb_search(range(rating_range)))
        .pdb_project::<MockItemHit>(
            mock_items::Column::Id,
            mock_items::Column::Description,
            projection,
        )?
        .pdb_order_by_score_desc_with_tiebreak(mock_items::Column::Id, mock_items::Column::Id, 10)?
        .pdb_limit(10)?)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let ddl = index_builder().build_sql()?;
    println!("-- Index DDL:\n{ddl};\n");

    let stmt = search_select()?.build(DbBackend::Postgres);
    println!("-- Scored & Highlighted Search SQL:\n{};\n", stmt.sql);

    let explain = sea_query_paradedb::diagnostics::explain_sql(
        &stmt.sql,
        ExplainOptions::default().analyze(true).verbose(true),
    )?;
    println!("-- EXPLAIN Pushdown Check:\n{explain};\n");

    let Ok(url) = std::env::var("PARADEDB_TEST_URL") else {
        println!(
            "Set PARADEDB_TEST_URL to create the fixture, run the search, and verify EXPLAIN pushdown."
        );
        return Ok(());
    };

    let mut options = ConnectOptions::new(url);
    options.max_connections(2);
    let db = Database::connect(options).await?;
    let manager = SchemaManager::new(&db);
    manager.create_pg_search_extension().await?;

    db.execute_unprepared("DROP TABLE IF EXISTS mock_items_example CASCADE")
        .await?;
    db.execute_unprepared(
        "CREATE TABLE mock_items_example (
            id SERIAL PRIMARY KEY,
            description TEXT NOT NULL,
            category VARCHAR(255) NOT NULL,
            rating INTEGER NOT NULL
        )",
    )
    .await?;
    db.execute_unprepared(
        "INSERT INTO mock_items_example (description, category, rating) VALUES
            ('Sleek running shoes', 'Footwear', 5),
            ('Waterproof hiking boots', 'Footwear', 4),
            ('Lightweight cotton t-shirt', 'Apparel', 3)",
    )
    .await?;

    manager
        .drop_paradedb_index("mock_items_example_idx", true)
        .await?;
    manager.create_paradedb_index(index_builder()).await?;

    let hits = search_select()?
        .pdb_into_model_checked::<_, MockItemHit>(&db)
        .await?;
    if hits.is_empty() {
        return Err("expected at least one scored mock_items hit".into());
    }
    for hit in &hits {
        println!(
            "hit id={} score={:.4} description={:?} snippet={:?}",
            hit.id, hit.score, hit.description, hit.snippet
        );
    }

    let plan = diagnostics::explain_with(
        &db,
        search_select()?.build(DbBackend::Postgres),
        ExplainOptions::default().analyze(true).verbose(true),
    )
    .await?;
    plan.assert_top_k_pushdown()
        .map_err(|err| format!("example query missed Top-K pushdown: {err}"))?;
    plan.assert_scores_enabled()
        .map_err(|err| format!("example query missed Scores: true: {err}"))?;
    println!("EXPLAIN confirmed ParadeDB Top-K pushdown with Scores: true");

    manager
        .drop_paradedb_index("mock_items_example_idx", true)
        .await?;
    db.execute_unprepared("DROP TABLE IF EXISTS mock_items_example CASCADE")
        .await?;
    Ok(())
}

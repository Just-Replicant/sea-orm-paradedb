#![cfg(feature = "migration")]

//! Live ParadeDB integration tests.
//!
//! Run with:
//! ```sh
//! PARADEDB_TEST_URL=postgres://db:db@localhost:5432/sea_orm_paradedb_test \
//!   cargo test -p sea-orm-paradedb --test live_pg17 -- --ignored --nocapture
//! ```

use sea_orm::{ConnectionTrait, Database, Statement};
use sea_orm_migration::prelude::*;
use sea_orm_paradedb::indexing::{
    ParadeDbField, ParadeDbIndex, Quantization, VectorField, VectorMetric,
};
use sea_orm_paradedb::migration::ParadeDbSchemaManagerExt;
use sea_orm_paradedb::synonym::{SynonymIndexCreateStatement, SynonymTableCreateStatement};
use sea_orm_paradedb::tokenizer::{
    ChineseConvert, JiebaOptions, LinderaLanguage, LinderaOptions, LiteralOptions, SimpleOptions,
    Tokenizer, UnicodeWordsOptions,
};
use sea_query::ExprTrait;

#[derive(DeriveIden)]
enum MockItems {
    Table,
    Id,
    Description,
    Category,
    Rating,
    Metadata,
    Embedding,
}

async fn query_one_string(db: &sea_orm::DatabaseConnection, sql: &str) -> String {
    let stmt = Statement::from_string(db.get_database_backend(), sql.to_owned());
    db.query_one_raw(stmt)
        .await
        .unwrap()
        .expect("row")
        .try_get_by_index::<String>(0)
        .unwrap()
}

async fn index_is_valid(db: &sea_orm::DatabaseConnection, name: &str) -> bool {
    let stmt = Statement::from_sql_and_values(
        db.get_database_backend(),
        "SELECT i.indisvalid FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid WHERE c.relname = $1",
        [name.into()],
    );
    db.query_one_raw(stmt)
        .await
        .unwrap()
        .map(|row| row.try_get_by_index::<bool>(0).unwrap())
        .unwrap_or(false)
}

#[tokio::test]
#[ignore = "requires a live ParadeDB instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_phase1_ddl_roundtrip() {
    let url = std::env::var("PARADEDB_TEST_URL")
        .unwrap_or_else(|_| "postgres://db:db@localhost:5432/sea_orm_paradedb_test".into());
    let db = Database::connect(&url).await.expect("connect to ParadeDB");
    let manager = SchemaManager::new(&db);

    manager.create_pg_search_extension().await.unwrap();

    let extversion = query_one_string(
        &db,
        "SELECT extversion FROM pg_extension WHERE extname = 'pg_search'",
    )
    .await;
    assert!(
        extversion.starts_with("0.28"),
        "expected pg_search 0.28.x, got {extversion}"
    );

    db.execute_unprepared("DROP TABLE IF EXISTS mock_items CASCADE")
        .await
        .unwrap();
    db.execute_unprepared(
        "CREATE TABLE mock_items (
            id SERIAL PRIMARY KEY,
            description TEXT,
            category VARCHAR(255),
            rating INTEGER,
            metadata JSONB,
            embedding pdb.vector(8)
        )",
    )
    .await
    .unwrap();
    db.execute_unprepared(
        "INSERT INTO mock_items (description, category, rating, metadata, embedding) VALUES
            ('Ergonomic metal keyboard', 'Electronics', 4, '{\"color\": \"Silver\"}', '[1,2,3,4,5,6,7,8]'),
            ('Plastic Keyboard', 'Electronics', 4, '{\"color\": \"Black\"}', '[2,3,4,5,6,7,8,9]'),
            ('Sleek running shoes', 'Footwear', 5, '{\"color\": \"Blue\"}', '[3,4,5,6,7,8,9,1]')",
    )
    .await
    .unwrap();

    let idx =
        ParadeDbIndex::create("phase1_search_idx")
            .on(MockItems::Table)
            .if_not_exists()
            .key(MockItems::Id)
            .field(
                ParadeDbField::col(MockItems::Description).with_tokenizer(Tokenizer::simple(
                    SimpleOptions::default()
                        .stemmer("english")
                        .k1(0.9)
                        .b(0.3)
                        .pnorms(true),
                )),
            )
            .field(
                ParadeDbField::col(MockItems::Description).with_tokenizer(Tokenizer::simple(
                    SimpleOptions::default().alias("description_simple"),
                )),
            )
            .field(
                ParadeDbField::col(MockItems::Category)
                    .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
            )
            .field(ParadeDbField::col(MockItems::Rating))
            .field(ParadeDbField::col(MockItems::Metadata).with_tokenizer(
                Tokenizer::unicode_words(UnicodeWordsOptions::default().columnar(true)),
            ))
            .field(
                ParadeDbField::json_text(MockItems::Metadata, "color").with_tokenizer(
                    Tokenizer::ngram_with(
                        2,
                        3,
                        sea_orm_paradedb::tokenizer::NgramOptions::default()
                            .alias("metadata_color_ngram"),
                    ),
                ),
            )
            .field(
                ParadeDbField::json_text(MockItems::Metadata, "color").with_tokenizer(
                    Tokenizer::literal(LiteralOptions::default().alias("metadata_color")),
                ),
            )
            .field(ParadeDbField::expr_alias(
                sea_query::Expr::cust(r#""rating" + 1"#),
                "rating_plus",
            ))
            .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
            .quantization(Quantization::disabled())
            .replication(2)
            .search_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            ))
            .target_segment_count(4);

    manager.create_paradedb_index(idx).await.unwrap();
    assert!(index_is_valid(&db, "phase1_search_idx").await);

    manager
        .alter_paradedb_index(ParadeDbIndex::alter("phase1_search_idx").replication(1))
        .await
        .unwrap();
    manager
        .reindex_paradedb_index("phase1_search_idx")
        .await
        .unwrap();
    assert!(index_is_valid(&db, "phase1_search_idx").await);
    manager
        .drop_paradedb_index("phase1_search_idx", true)
        .await
        .unwrap();

    let partial = ParadeDbIndex::create("phase1_partial_idx")
        .on(MockItems::Table)
        .key(MockItems::Id)
        .field(ParadeDbField::col(MockItems::Description))
        .and_where(sea_query::Expr::col(MockItems::Rating).gt(0));
    manager.create_paradedb_index(partial).await.unwrap();
    assert!(index_is_valid(&db, "phase1_partial_idx").await);
    manager
        .drop_paradedb_index("phase1_partial_idx", true)
        .await
        .unwrap();

    let idx_v2 = ParadeDbIndex::create("phase1_search_idx_v2")
        .on(MockItems::Table)
        .if_not_exists()
        .key(MockItems::Id)
        .field(
            ParadeDbField::col(MockItems::Description).with_tokenizer(Tokenizer::jieba(
                JiebaOptions::default().chinese_convert(ChineseConvert::T2s),
            )),
        )
        .field(
            ParadeDbField::col(MockItems::Category).with_tokenizer(Tokenizer::lindera(
                LinderaLanguage::Japanese,
                LinderaOptions::default().nfkc(true),
            )),
        );
    manager
        .create_paradedb_index_concurrently(idx_v2)
        .await
        .unwrap();
    assert!(index_is_valid(&db, "phase1_search_idx_v2").await);
    manager
        .drop_paradedb_index_concurrently("phase1_search_idx_v2", true)
        .await
        .unwrap();
    assert!(!index_is_valid(&db, "phase1_search_idx_v2").await);

    db.execute_unprepared("DROP TABLE IF EXISTS phase1_synonyms CASCADE")
        .await
        .unwrap();
    manager
        .create_synonym_table(
            SynonymTableCreateStatement::new(Alias::new("phase1_synonyms")).if_not_exists(),
        )
        .await
        .unwrap();
    manager
        .create_synonym_index(
            SynonymIndexCreateStatement::new("phase1_synonyms_idx", Alias::new("phase1_synonyms"))
                .with_tokenizer(Tokenizer::simple(
                    SimpleOptions::default().stemmer("english"),
                )),
        )
        .await
        .unwrap();
    assert!(index_is_valid(&db, "phase1_synonyms_idx").await);
}

#![cfg(feature = "migration")]

//! Live ParadeDB integration tests.
//!
//! Run with:
//! ```sh
//! PARADEDB_TEST_URL=postgres://db:db@localhost:5432/sea_orm_paradedb_test \
//!   cargo test -p sea-orm-paradedb --test live_pg17 -- --ignored --nocapture
//! ```

use sea_orm::{ConnectOptions, ConnectionTrait, Database, Statement};
use sea_orm_migration::prelude::*;
use sea_orm_paradedb::indexing::{
    ParadeDbField, ParadeDbIndex, Quantization, VectorField, VectorMetric,
};
use sea_orm_paradedb::migration::{
    ParadeDbSchemaManagerExt, drop_invalid_paradedb_indexes, ensure_pg_search_ready,
    paradedb_index_status, pg_search_extversion,
};
use sea_orm_paradedb::synonym::{
    SynonymIndexCreateStatement, SynonymTableCreateStatement, SynonymTableDropStatement,
};
use sea_orm_paradedb::tokenizer::{
    ChineseCompatibleOptions, ChineseConvert, EdgeNgramOptions, IcuOptions, JiebaOptions,
    LinderaLanguage, LinderaOptions, LiteralNormalizedOptions, LiteralOptions, NgramOptions,
    RegexPatternOptions, SimpleOptions, SourceCodeOptions, TokenChar, Tokenizer,
    UnicodeWordsOptions, WhitespaceOptions,
};
use sea_orm_paradedb::{MIN_PG_SEARCH_VERSION, pg_search_version_meets_floor};
use sea_query::ExprTrait;
use tokio::sync::Mutex;

static PREPARE_LOCK: Mutex<()> = Mutex::const_new(());

#[derive(DeriveIden)]
enum MockItems {
    Id,
    Description,
    Category,
    Rating,
    Metadata,
    Tags,
    Embedding,
    TenantId,
}

fn test_url() -> String {
    std::env::var("PARADEDB_TEST_URL")
        .unwrap_or_else(|_| "postgres://db:db@localhost:5432/sea_orm_paradedb_test".into())
}

async fn connect() -> sea_orm::DatabaseConnection {
    Database::connect(&test_url())
        .await
        .expect("connect to ParadeDB")
}

async fn connect_single() -> sea_orm::DatabaseConnection {
    let mut options = ConnectOptions::new(test_url());
    options.max_connections(1);
    Database::connect(options)
        .await
        .expect("connect to ParadeDB")
}

async fn prepare(db: &sea_orm::DatabaseConnection) -> String {
    let _guard = PREPARE_LOCK.lock().await;
    let manager = SchemaManager::new(db);
    manager.create_pg_search_extension().await.unwrap();
    let version = pg_search_extversion(db).await.unwrap();
    eprintln!("pg_search extversion = {version}");
    version
}

async fn reset_items_table(db: &sea_orm::DatabaseConnection, table: &str) {
    db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table} CASCADE"))
        .await
        .unwrap();
    db.execute_unprepared(&format!(
        "CREATE TABLE {table} (
            id SERIAL PRIMARY KEY,
            description TEXT,
            category VARCHAR(255),
            rating INTEGER,
            metadata JSONB,
            tags TEXT[],
            embedding pdb.vector(8),
            tenant_id INTEGER
        )"
    ))
    .await
    .unwrap();
    db.execute_unprepared(&format!(
        "INSERT INTO {table} (description, category, rating, metadata, tags, embedding, tenant_id) VALUES
            ('Ergonomic metal keyboard', 'Electronics', 4, '{{\"color\": \"Silver\"}}', ARRAY['usb','wireless'], '[1,2,3,4,5,6,7,8]', 1),
            ('Plastic Keyboard', 'Electronics', 4, '{{\"color\": \"Black\"}}', ARRAY['usb'], '[2,3,4,5,6,7,8,9]', 1),
            ('Sleek running shoes', 'Footwear', 5, '{{\"color\": \"Blue\"}}', ARRAY['sport'], '[3,4,5,6,7,8,9,1]', 2)"
    ))
    .await
    .unwrap();
}

async fn assert_index_ready(db: &sea_orm::DatabaseConnection, name: &str) {
    let status = paradedb_index_status(db, name)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("missing index {name}"));
    assert!(
        status.is_ready(),
        "{name} is not valid/ready/live: {status:?}"
    );
}

async fn show_scalar_partition_guc(db: &sea_orm::DatabaseConnection) -> String {
    let stmt = Statement::from_string(
        db.get_database_backend(),
        "SHOW paradedb.vector_allow_scalar_partition".to_owned(),
    );
    db.query_one_raw(stmt)
        .await
        .unwrap()
        .expect("guc row")
        .try_get_by_index::<String>(0)
        .unwrap()
}

#[tokio::test]
#[ignore = "requires a live ParadeDB instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_phase1_ddl_roundtrip() {
    let db = connect().await;
    let manager = SchemaManager::new(&db);
    let table = "phase1_roundtrip_items";

    let extversion = prepare(&db).await;
    if pg_search_version_meets_floor(&extversion) {
        ensure_pg_search_ready(&db).await.unwrap();
    } else {
        eprintln!(
            "pg_search {extversion} is below the library floor {MIN_PG_SEARCH_VERSION}; continuing DDL coverage on this instance"
        );
    }

    reset_items_table(&db, table).await;
    for name in [
        "phase1_search_idx",
        "phase1_partial_idx",
        "phase1_composite_idx",
        "phase1_search_idx_v2",
        "phase1_synonyms_idx",
        "phase1_tenant_vec_idx",
    ] {
        manager.drop_paradedb_index(name, true).await.unwrap();
    }

    let idx =
        ParadeDbIndex::create("phase1_search_idx")
            .on(table)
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
            .field(ParadeDbField::array(MockItems::Tags))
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
    assert_index_ready(&db, "phase1_search_idx").await;

    manager
        .alter_paradedb_index(ParadeDbIndex::alter("phase1_search_idx").replication(1))
        .await
        .unwrap();
    manager
        .reindex_paradedb_index("phase1_search_idx")
        .await
        .unwrap();
    assert_index_ready(&db, "phase1_search_idx").await;
    manager
        .drop_paradedb_index("phase1_search_idx", true)
        .await
        .unwrap();

    let partial = ParadeDbIndex::create("phase1_partial_idx")
        .on(table)
        .key(MockItems::Id)
        .field(ParadeDbField::col(MockItems::Description))
        .and_where(sea_query::Expr::col(MockItems::Rating).gt(0));
    manager.create_paradedb_index(partial).await.unwrap();
    assert_index_ready(&db, "phase1_partial_idx").await;
    manager
        .drop_paradedb_index("phase1_partial_idx", true)
        .await
        .unwrap();

    db.execute_unprepared("DROP TYPE IF EXISTS phase1_item_fields")
        .await
        .unwrap();
    db.execute_unprepared(
        "CREATE TYPE phase1_item_fields AS (description TEXT, category TEXT, rating INTEGER)",
    )
    .await
    .unwrap();
    let composite = ParadeDbIndex::create("phase1_composite_idx")
        .on(table)
        .key(MockItems::Id)
        .field(ParadeDbField::composite(
            [
                MockItems::Description,
                MockItems::Category,
                MockItems::Rating,
            ],
            Alias::new("phase1_item_fields"),
        ));
    manager.create_paradedb_index(composite).await.unwrap();
    assert_index_ready(&db, "phase1_composite_idx").await;
    manager
        .drop_paradedb_index("phase1_composite_idx", true)
        .await
        .unwrap();

    let idx_v2 = ParadeDbIndex::create("phase1_search_idx_v2")
        .on(table)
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
    assert_index_ready(&db, "phase1_search_idx_v2").await;
    manager
        .drop_paradedb_index_concurrently("phase1_search_idx_v2", true)
        .await
        .unwrap();
    assert!(
        paradedb_index_status(&db, "phase1_search_idx_v2")
            .await
            .unwrap()
            .is_none()
    );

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
    assert_index_ready(&db, "phase1_synonyms_idx").await;
    manager
        .drop_paradedb_index("phase1_synonyms_idx", true)
        .await
        .unwrap();
    manager
        .drop_synonym_table(
            SynonymTableDropStatement::new(Alias::new("phase1_synonyms")).if_exists(),
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a live ParadeDB instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_all_tokenizers_create_indexes() {
    let db = connect().await;
    let manager = SchemaManager::new(&db);
    let table = "phase1_tok_items";
    prepare(&db).await;
    reset_items_table(&db, table).await;

    let tokenizers = [
        (
            "unicode_words",
            Tokenizer::unicode_words(UnicodeWordsOptions::default()),
        ),
        (
            "simple",
            Tokenizer::simple(SimpleOptions::default().stemmer("english")),
        ),
        ("icu", Tokenizer::icu(IcuOptions::default())),
        (
            "chinese_compatible",
            Tokenizer::chinese_compatible(ChineseCompatibleOptions::default()),
        ),
        ("jieba", Tokenizer::jieba(JiebaOptions::default())),
        (
            "lindera",
            Tokenizer::lindera(
                LinderaLanguage::Japanese,
                LinderaOptions::default().nfkc(true),
            ),
        ),
        ("literal", Tokenizer::literal(LiteralOptions::default())),
        (
            "literal_normalized",
            Tokenizer::literal_normalized(LiteralNormalizedOptions::default().trim(true)),
        ),
        (
            "ngram",
            Tokenizer::ngram_with(2, 3, NgramOptions::default()),
        ),
        (
            "edge_ngram",
            Tokenizer::edge_ngram_with(
                2,
                5,
                EdgeNgramOptions::default().token_chars([TokenChar::Letter, TokenChar::Digit]),
            ),
        ),
        (
            "regex_pattern",
            Tokenizer::regex_pattern_with(r"(?i)\bh\w*", RegexPatternOptions::default()),
        ),
        (
            "source_code",
            Tokenizer::source_code(SourceCodeOptions::default()),
        ),
        (
            "whitespace",
            Tokenizer::whitespace(WhitespaceOptions::default()),
        ),
    ];

    for (name, tokenizer) in tokenizers {
        let idx_name = format!("phase1_tok_{name}_idx");
        manager.drop_paradedb_index(&idx_name, true).await.unwrap();
        let idx = ParadeDbIndex::create(&idx_name)
            .on(table)
            .key(MockItems::Id)
            .field(ParadeDbField::col(MockItems::Description).with_tokenizer(tokenizer));
        manager.create_paradedb_index(idx).await.unwrap();
        assert_index_ready(&db, &idx_name).await;
        manager.drop_paradedb_index(&idx_name, true).await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires a live ParadeDB instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_scalar_partition_resets_guc() {
    let db = connect_single().await;
    let manager = SchemaManager::new(&db);
    let table = "phase1_guc_items";
    prepare(&db).await;
    manager
        .drop_paradedb_index("phase1_tenant_vec_idx", true)
        .await
        .unwrap();
    reset_items_table(&db, table).await;

    let idx = ParadeDbIndex::create("phase1_tenant_vec_idx")
        .on(table)
        .key(MockItems::Id)
        .field(ParadeDbField::col(MockItems::Description))
        .field(ParadeDbField::col(MockItems::TenantId))
        .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
        .partition_by([MockItems::TenantId])
        .allow_scalar_partition();
    manager.create_paradedb_index(idx).await.unwrap();
    assert_index_ready(&db, "phase1_tenant_vec_idx").await;

    let setting = show_scalar_partition_guc(&db).await;
    assert!(
        setting == "off" || setting.is_empty(),
        "expected vector partition GUC to be reset, got {setting:?}"
    );

    manager
        .drop_paradedb_index("phase1_tenant_vec_idx", true)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a live ParadeDB instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_drop_invalid_index_helper_is_noop_when_valid() {
    let db = connect().await;
    let manager = SchemaManager::new(&db);
    let table = "phase1_valid_items";
    prepare(&db).await;
    manager
        .drop_paradedb_index("phase1_valid_idx", true)
        .await
        .unwrap();
    reset_items_table(&db, table).await;

    let idx = ParadeDbIndex::create("phase1_valid_idx")
        .on(table)
        .key(MockItems::Id)
        .field(ParadeDbField::col(MockItems::Description));
    manager.create_paradedb_index(idx).await.unwrap();
    let dropped = drop_invalid_paradedb_indexes(&db, "phase1_valid_idx")
        .await
        .unwrap();
    assert_eq!(dropped, 0);
    assert_index_ready(&db, "phase1_valid_idx").await;
    manager
        .drop_paradedb_index("phase1_valid_idx", true)
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a live ParadeDB instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_pg_search_meets_floor() {
    let db = connect().await;
    let version = prepare(&db).await;
    assert!(
        pg_search_version_meets_floor(&version),
        "expected pg_search >= {MIN_PG_SEARCH_VERSION}, got {version}"
    );
    ensure_pg_search_ready(&db).await.unwrap();
}

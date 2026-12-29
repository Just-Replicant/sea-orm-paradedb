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
    WeightRange,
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

/// Future wrapper that catches panics from polling `F` so async live tests can
/// drop temporary tables and indexes even when an `assert!` or `.unwrap()` panics.
struct CatchUnwind<F>(std::panic::AssertUnwindSafe<F>);

impl<F: std::future::Future> std::future::Future for CatchUnwind<F> {
    type Output = std::thread::Result<F::Output>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        // SAFETY: structural pin projection to the inner future.
        let inner = unsafe { self.map_unchecked_mut(|s| &mut s.0.0) };
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inner.poll(cx))) {
            Ok(std::task::Poll::Pending) => std::task::Poll::Pending,
            Ok(std::task::Poll::Ready(val)) => std::task::Poll::Ready(Ok(val)),
            Err(payload) => std::task::Poll::Ready(Err(payload)),
        }
    }
}

async fn with_cleanup<F>(
    db: &sea_orm::DatabaseConnection,
    indexes: &[&str],
    tables: &[&str],
    body: F,
) where
    F: std::future::Future<Output = ()>,
{
    let outcome = CatchUnwind(std::panic::AssertUnwindSafe(body)).await;
    let manager = SchemaManager::new(db);
    for idx in indexes {
        let _ = manager.drop_paradedb_index(idx, true).await;
    }
    for tbl in tables {
        let _ = db
            .execute_unprepared(&format!("DROP TABLE IF EXISTS \"{tbl}\" CASCADE"))
            .await;
    }
    if let Err(payload) = outcome {
        std::panic::resume_unwind(payload);
    }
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

fn require_floor() -> bool {
    std::env::var("PARADEDB_REQUIRE_FLOOR").ok().as_deref() == Some("1")
}

/// Document-form `pdb.more_like_this` is part of the 0.28.1+ contract.
/// Local instances below the floor skip only that query unless CI requires the floor.
fn allow_more_like_this_document(version: &str) -> bool {
    if pg_search_version_meets_floor(version) {
        return true;
    }
    assert!(
        !require_floor(),
        "expected pg_search >= {MIN_PG_SEARCH_VERSION}, got {version}"
    );
    eprintln!(
        "skipping pdb.more_like_this(document) live check: pg_search {version} is below {MIN_PG_SEARCH_VERSION}"
    );
    false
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
    if !pg_search_version_meets_floor(&version) {
        assert!(
            !require_floor(),
            "expected pg_search >= {MIN_PG_SEARCH_VERSION}, got {version}"
        );
        eprintln!(
            "pg_search {version} is below the library floor {MIN_PG_SEARCH_VERSION}; set PARADEDB_REQUIRE_FLOOR=1 to fail this check"
        );
        return;
    }
    ensure_pg_search_ready(&db).await.unwrap();
}

async fn reset_phase2_table(db: &sea_orm::DatabaseConnection, table: &str) {
    db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table} CASCADE"))
        .await
        .unwrap();
    db.execute_unprepared(&format!(
        "CREATE TABLE {table} (
            id SERIAL PRIMARY KEY,
            description TEXT,
            category VARCHAR(255),
            rating INTEGER,
            weight_range int4range
        )"
    ))
    .await
    .unwrap();
    db.execute_unprepared(&format!(
        "INSERT INTO {table} (description, category, rating, weight_range) VALUES
            ('Sleek running shoes for trails', 'footwear', 5, '[8,12]'),
            ('Waterproof hiking boots', 'footwear', 4, '[10,14]'),
            ('Lightweight cotton t-shirt', 'apparel', 3, '[1,2]')"
    ))
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires a live ParadeDB instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_phase2_lexical_search_roundtrip() {
    use sea_orm::sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
    use sea_orm::{ConnectionTrait, DbBackend, Statement};
    use sea_orm_paradedb::prelude::*;
    use sea_orm_paradedb::tokenizer::UnicodeWordsOptions;

    let db = connect().await;
    let manager = SchemaManager::new(&db);
    let table = "phase2_search_items";
    let syn_table = "phase2_synonyms";
    let version = prepare(&db).await;

    manager
        .drop_paradedb_index("phase2_search_idx", true)
        .await
        .unwrap();
    manager
        .drop_paradedb_index("phase2_syn_idx", true)
        .await
        .unwrap();
    manager
        .drop_paradedb_index("phase2_syn_en_idx", true)
        .await
        .unwrap();
    manager
        .drop_synonym_table(SynonymTableDropStatement::new(syn_table).if_exists())
        .await
        .unwrap();
    reset_phase2_table(&db, table).await;

    let idx =
        ParadeDbIndex::create("phase2_search_idx")
            .on(table)
            .key(MockItems::Id)
            .field(ParadeDbField::col(MockItems::Description).with_tokenizer(
                Tokenizer::unicode_words(UnicodeWordsOptions::default().columnar(true)),
            ))
            .field(
                ParadeDbField::col(MockItems::Description).with_tokenizer(Tokenizer::simple(
                    SimpleOptions::default()
                        .stemmer("english")
                        .alias("description_en"),
                )),
            )
            .field(
                ParadeDbField::col(MockItems::Category)
                    .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
            )
            .field(ParadeDbField::col(MockItems::Rating))
            .field(ParadeDbField::col(MockItems::WeightRange));
    manager.create_paradedb_index(idx).await.unwrap();
    assert_index_ready(&db, "phase2_search_idx").await;

    manager
        .create_synonym_table(SynonymTableCreateStatement::new(syn_table).if_not_exists())
        .await
        .unwrap();
    db.execute_unprepared(&format!(
        "INSERT INTO {syn_table} (rule) VALUES ('sneakers => running shoes')"
    ))
    .await
    .unwrap();
    manager
        .create_synonym_index(SynonymIndexCreateStatement::new(
            "phase2_syn_idx",
            syn_table,
        ))
        .await
        .unwrap();
    manager
        .create_synonym_index(
            SynonymIndexCreateStatement::new("phase2_syn_en_idx", syn_table).with_tokenizer(
                Tokenizer::simple(SimpleOptions::default().stemmer("english")),
            ),
        )
        .await
        .unwrap();

    let count_for = |cond: Expr| {
        let (sql, vals) = Query::select()
            .expr(Expr::cust("count(*)::bigint"))
            .from(Alias::new(table))
            .and_where(cond)
            .build(PostgresQueryBuilder);
        Statement::from_sql_and_values(DbBackend::Postgres, sql, vals)
    };

    let queries = vec![
        (
            Expr::col(MockItems::Description).pdb_match_any("running shoes"),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_alias("description_en")
                .unwrap()
                .pdb_match_any(fuzzy("runing", 2).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Category).pdb_term_set(Vec::<String>::new()),
            0_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(
                ProximityExpr::term("sleek")
                    .unwrap()
                    .within_ordered(1, ProximityExpr::term("shoes").unwrap()),
            ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_search(parse("description:running", ParseOptions::default()).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(regex("run.*").unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_phrase("running shoes"),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_search(phrase_prefix(["running", "sh"], Some(50)).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(
                match_query(
                    "running shoes",
                    MatchOptions::default()
                        .tokenizer(Tokenizer::whitespace(WhitespaceOptions::default()))
                        .conjunction_mode(true),
                )
                .unwrap(),
            ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Rating).pdb_search(range(
                BoundRange::int4(RangeLimit::Inclusive(5), RangeLimit::Inclusive(5)).unwrap(),
            )),
            1_i64,
        ),
        (
            Expr::col(MockItems::WeightRange).pdb_search(range_term(
                BoundRange::int4(RangeLimit::Exclusive(10), RangeLimit::Inclusive(12)).unwrap(),
                RangeTermRelation::Intersects,
            )),
            2_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(exists()),
            3_i64,
        ),
        (
            Expr::col(MockItems::Id)
                .pdb_more_like_this_id(
                    1_i32,
                    MoreLikeThisOptions::default().fields(["description"]),
                )
                .unwrap(),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_match_any(
                expand_subquery("sneakers", Alias::new("rule"), Alias::new(syn_table)).unwrap(),
            ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_phrase(
                expand_subquery("sneakers", Alias::new("rule"), Alias::new(syn_table)).unwrap(),
            ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_alias("description_en")
                .unwrap()
                .pdb_match_any(
                    expand_subquery("sneakers", Alias::new("rule"), Alias::new(syn_table)).unwrap(),
                ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_search(parse_with_field("sneakers", ParseOptions::default()).unwrap()),
            0_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_search(parse_with_field("running", ParseOptions::default()).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_match_all("running shoes"),
            1_i64,
        ),
        (Expr::col(MockItems::Category).pdb_term("footwear"), 2_i64),
        (
            table_search(
                Alias::new(table),
                parse("description:running", ParseOptions::default()).unwrap(),
            ),
            1_i64,
        ),
        (Expr::col(MockItems::Id).pdb_search(all()), 3_i64),
        (Expr::col(MockItems::Id).pdb_search(empty()), 0_i64),
        (
            Expr::col(MockItems::WeightRange).pdb_search(range_term_value(11_i32)),
            2_i64,
        ),
        (
            Expr::col(MockItems::WeightRange).pdb_search(range_term(
                BoundRange::int4(RangeLimit::Inclusive(7), RangeLimit::Inclusive(13)).unwrap(),
                RangeTermRelation::Contains,
            )),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(
                regex_phrase(["run.*", "shoes"], RegexPhraseOptions::default()).unwrap(),
            ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_search(fuzzy_term("shoes", FuzzyTermOptions::default().distance(1)).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(phrase("running shoes", Some(0)).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(
                ProximityExpr::term("sleek")
                    .unwrap()
                    .within(1, ProximityExpr::term("shoes").unwrap()),
            ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_alias("description_en")
                .unwrap()
                .pdb_search(
                    match_query(
                        "running shoes",
                        MatchOptions::default().tokenizer(Tokenizer::simple(
                            SimpleOptions::default().stemmer("english"),
                        )),
                    )
                    .unwrap(),
                ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_match_any(boost("running shoes", 0.0).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::WeightRange).pdb_search(range_term(
                BoundRange::int4(RangeLimit::Inclusive(7), RangeLimit::Inclusive(13)).unwrap(),
                RangeTermRelation::Within,
            )),
            0_i64,
        ),
        (
            Expr::col(MockItems::WeightRange).pdb_search(range_term(
                BoundRange::int4(RangeLimit::Inclusive(11), RangeLimit::Inclusive(11)).unwrap(),
                RangeTermRelation::Within,
            )),
            2_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(phrase("shoes running", Some(2)).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_match_any(
                tokenize(
                    "running shoes",
                    &Tokenizer::whitespace(WhitespaceOptions::default()),
                )
                .unwrap(),
            ),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(prox_not(
                ProximityExpr::term("shoes").unwrap(),
                ProximityExpr::term("hiking").unwrap(),
                Some(0),
                None,
            )),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(
                expand_subquery("sneakers", Alias::new("rule"), Alias::new(syn_table)).unwrap(),
            ),
            1_i64,
        ),
        (Expr::col(MockItems::Rating).pdb_term_set([5_i32, 4]), 2_i64),
        (
            Expr::col(MockItems::Description)
                .pdb_search(phrase_array(["running", "shoes"]).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_search(match_disjunction("running shoes").unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description).pdb_search(term("footwear")),
            0_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_match_any(const_score("running shoes", 1.0).unwrap()),
            1_i64,
        ),
        (
            Expr::col(MockItems::Description)
                .pdb_search(match_conjunction("running shoes").unwrap()),
            1_i64,
        ),
    ];

    for (idx, (cond, expected)) in queries.into_iter().enumerate() {
        let stmt = count_for(cond);
        let row = db
            .query_one_raw(stmt)
            .await
            .unwrap_or_else(|err| panic!("phase2 query {idx} failed: {err}"))
            .unwrap();
        let cnt: i64 = row.try_get_by_index(0).unwrap();
        assert_eq!(cnt, expected, "phase2 query {idx}");
    }

    if allow_more_like_this_document(&version) {
        let stmt = count_for(
            Expr::col(MockItems::Id)
                .pdb_more_like_this_doc(
                    &serde_json::json!({"description": "running shoes"}),
                    MoreLikeThisOptions::default(),
                )
                .unwrap(),
        );
        let row = db
            .query_one_raw(stmt)
            .await
            .unwrap_or_else(|err| panic!("phase2 more_like_this document query failed: {err}"))
            .unwrap();
        let cnt: i64 = row.try_get_by_index(0).unwrap();
        assert_eq!(cnt, 1, "phase2 more_like_this document query");
    }

    let (explain_sql, explain_vals) = Query::select()
        .column(MockItems::Id)
        .from(Alias::new(table))
        .and_where(Expr::col(MockItems::Description).pdb_match_any("running shoes"))
        .build(PostgresQueryBuilder);
    let explain_stmt = Statement::from_sql_and_values(
        DbBackend::Postgres,
        format!("EXPLAIN {explain_sql}"),
        explain_vals,
    );
    let plan_rows = db.query_all_raw(explain_stmt).await.unwrap();
    let plan = plan_rows
        .iter()
        .map(|row| row.try_get_by_index::<String>(0).unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        plan.contains("Custom Scan") && plan.contains("ParadeDB"),
        "expected Custom Scan (ParadeDB Base Scan) in EXPLAIN plan, got:\n{plan}"
    );

    manager
        .drop_paradedb_index("phase2_search_idx", true)
        .await
        .unwrap();
    manager
        .drop_paradedb_index("phase2_syn_idx", true)
        .await
        .unwrap();
    manager
        .drop_paradedb_index("phase2_syn_en_idx", true)
        .await
        .unwrap();
    manager
        .drop_synonym_table(SynonymTableDropStatement::new(syn_table).if_exists())
        .await
        .unwrap();
    db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table} CASCADE"))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a live ParadeDB instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_phase3_scoring_snippets_and_diagnostics() {
    use sea_orm::DbBackend;
    use sea_orm::sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
    use sea_orm_paradedb::diagnostics::{
        self, ExplainOptions, VerifyAllIndexesOptions, VerifyIndexOptions,
    };
    use sea_orm_paradedb::prelude::*;
    use sea_orm_paradedb::search;

    let db = connect().await;
    let version = prepare(&db).await;
    let manager = SchemaManager::new(&db);
    let table = "phase3_search_items";
    let idx_name = "phase3_search_idx";
    reset_items_table(&db, table).await;

    let idx = ParadeDbIndex::create(idx_name)
        .on(table)
        .key(MockItems::Id)
        .field(
            ParadeDbField::col(MockItems::Description).with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .field(
            ParadeDbField::col(MockItems::Category)
                .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
        )
        .field(ParadeDbField::col(MockItems::Rating))
        .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
        .quantization(Quantization::disabled());
    manager.create_paradedb_index(idx).await.unwrap();
    assert_index_ready(&db, idx_name).await;

    // Score, explain_score, snippet, snippets, snippet_positions
    let score_expr = search::score(MockItems::Id);
    let explain_expr = search::explain_score(MockItems::Id);
    let snip_expr = search::snippet(
        MockItems::Description,
        SnippetOptions::default()
            .start_tag("<mark>")
            .end_tag("</mark>")
            .max_num_chars(120),
    )
    .unwrap();
    let snips_expr = search::snippets(
        MockItems::Description,
        SnippetsOptions::default()
            .start_tag("<mark>")
            .end_tag("</mark>")
            .limit(2)
            .offset(0)
            .sort_by(SnippetSortBy::Position),
    )
    .unwrap();
    let pos_expr = search::snippet_positions_json_expr(
        Expr::col(MockItems::Description),
        SnippetPositionsOptions::default().limit(2).offset(0),
    )
    .unwrap();

    let (sql, vals) = Query::select()
        .column(MockItems::Id)
        .expr_as(score_expr.clone(), "score")
        .expr_as(explain_expr, "explain")
        .expr_as(snip_expr, "snippet")
        .expr_as(snips_expr, "snippets")
        .expr_as(pos_expr, "positions")
        .from(Alias::new(table))
        .and_where(Expr::col(MockItems::Description).pdb_match_any("running shoes"))
        .order_by_expr(score_expr, sea_query::Order::Desc)
        .order_by(MockItems::Id, sea_query::Order::Asc)
        .limit(5)
        .build(PostgresQueryBuilder);
    let stmt = Statement::from_sql_and_values(DbBackend::Postgres, sql, vals);

    let plan = diagnostics::explain_with(
        &db,
        stmt.clone(),
        ExplainOptions::default().analyze(true).verbose(true),
    )
    .await
    .unwrap();
    assert!(
        plan.uses_paradedb_scan(),
        "expected ParadeDB Custom Scan, got:\n{}",
        plan.text()
    );
    assert!(
        plan.scores_enabled(),
        "expected Scores: true on the ParadeDB scan, got:\n{}",
        plan.text()
    );
    assert!(
        plan.uses_top_k(),
        "expected Top-K pushdown, got:\n{}",
        plan.text()
    );

    let rows = db.query_all_raw(stmt).await.unwrap();
    assert!(!rows.is_empty());
    let top_score: f32 = rows[0].try_get("", "score").unwrap();
    assert!(top_score > 0.0);
    let top_snippet: String = rows[0].try_get("", "snippet").unwrap();
    assert!(top_snippet.contains("<mark>"));
    let snippets: Vec<String> = rows[0].try_get("", "snippets").unwrap();
    assert!(!snippets.is_empty());
    assert!(snippets.iter().any(|snippet| snippet.contains("<mark>")));
    let positions_json: serde_json::Value = rows[0].try_get("", "positions").unwrap();
    let positions = search::decode_snippet_positions(&positions_json).unwrap();
    assert!(!positions.is_empty());
    let explain_json: serde_json::Value = rows[0].try_get("", "explain").unwrap();
    assert!(
        explain_json.is_object() || explain_json.is_array() || explain_json.is_string(),
        "expected pdb.explain_score JSON, got {explain_json}"
    );

    live_phase3_select_ext_roundtrip(&db, table).await;

    if !pg_search_version_meets_floor(&version) {
        eprintln!(
            "skipping pdb.* diagnostics live checks: pg_search {version} is below {MIN_PG_SEARCH_VERSION}"
        );
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table} CASCADE"))
            .await
            .unwrap();
        return;
    }

    // Diagnostics roundtrip
    let ver = diagnostics::version_info(&db).await.unwrap();
    assert!(!ver.version.is_empty());
    let idxs = diagnostics::indexes(&db).await.unwrap();
    assert!(idxs.iter().any(|i| i.indexname == idx_name));
    let schema_rows = diagnostics::schema(&db, idx_name).await.unwrap();
    assert!(!schema_rows.is_empty());
    let fields_json = diagnostics::index_fields(&db, idx_name).await.unwrap();
    assert!(fields_json.is_object() || fields_json.is_array());
    let segs = diagnostics::index_segments(&db, idx_name).await.unwrap();
    assert!(!segs.is_empty());
    let info = diagnostics::index_info(&db, idx_name, Some(false))
        .await
        .unwrap();
    assert!(!info.is_empty());
    let _ = diagnostics::index_created_at(&db, idx_name).await.unwrap();
    let _ = diagnostics::index_created_by(&db, idx_name).await.unwrap();
    let checks = diagnostics::verify_index(&db, idx_name, VerifyIndexOptions::default())
        .await
        .unwrap();
    assert!(checks.iter().all(|c| c.passed));
    let all_checks = diagnostics::verify_all_indexes(
        &db,
        VerifyAllIndexesOptions::default().index_pattern("phase3_%"),
    )
    .await
    .unwrap();
    assert!(all_checks.iter().all(|c| c.passed));
    let _ = diagnostics::merge_info(&db, idx_name).await.unwrap();
    let _ = diagnostics::vacuum_info(&db, idx_name).await.unwrap();
    let _ = diagnostics::layer_sizes(&db, idx_name).await.unwrap();
    let _ = diagnostics::background_layer_sizes(&db, idx_name)
        .await
        .unwrap();
    let _ = diagnostics::combined_layer_sizes(&db, idx_name)
        .await
        .unwrap();
    let storage = diagnostics::storage_info(&db, idx_name).await.unwrap();
    assert!(!storage.is_empty());
    let _ = diagnostics::page_info(&db, idx_name, storage[0].block)
        .await
        .unwrap();
    let _ = diagnostics::find_ctid(&db, idx_name, "(0,1)")
        .await
        .unwrap();
    let _ = diagnostics::merge_lock_garbage_collect(&db, idx_name)
        .await
        .unwrap();
    let _ = diagnostics::index_layer_info(&db).await.unwrap();

    live_phase3_synonym_and_vector_diagnostics(&db, &manager, idx_name).await;

    manager
        .drop_paradedb_index("phase3_syn_idx", true)
        .await
        .unwrap();
    manager
        .drop_synonym_table(SynonymTableDropStatement::new("phase3_synonyms").if_exists())
        .await
        .unwrap();
    db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table} CASCADE"))
        .await
        .unwrap();
}

async fn live_phase3_synonym_and_vector_diagnostics(
    db: &sea_orm::DatabaseConnection,
    manager: &SchemaManager<'_>,
    idx_name: &str,
) {
    use sea_orm_paradedb::diagnostics;

    manager
        .drop_paradedb_index("phase3_syn_idx", true)
        .await
        .unwrap();
    manager
        .drop_synonym_table(SynonymTableDropStatement::new("phase3_synonyms").if_exists())
        .await
        .unwrap();
    manager
        .create_synonym_table(SynonymTableCreateStatement::new("phase3_synonyms").if_not_exists())
        .await
        .unwrap();
    db.execute_unprepared(
        "INSERT INTO phase3_synonyms (rule) VALUES ('sneakers => running shoes')",
    )
    .await
    .unwrap();
    manager
        .create_synonym_index(SynonymIndexCreateStatement::new(
            "phase3_syn_idx",
            "phase3_synonyms",
        ))
        .await
        .unwrap();
    let expansion = diagnostics::synonym_expansion(db, "phase3_syn_idx", "sneakers")
        .await
        .unwrap();
    assert!(
        !expansion.is_empty(),
        "expected pdb.synonym_expansion rows for sneakers"
    );

    let dims = diagnostics::vector_dims(db, "[1,2,3,4,5,6,7,8]")
        .await
        .unwrap();
    assert_eq!(dims, 8);
    let _ = diagnostics::vector_info(db, idx_name, "embedding")
        .await
        .unwrap();
    let config = diagnostics::vector_config(db, idx_name, "embedding")
        .await
        .unwrap();
    assert!(!config.is_empty());
    assert!(
        !config[0].quantized,
        "phase3 disables quantization for 8-d embeddings"
    );
    assert_eq!(config[0].layers, None);
    assert_eq!(config[0].bytes_per_row, None);
    assert_eq!(config[0].settings_version, None);
    let _ = diagnostics::vector_clusters(db, idx_name, "embedding")
        .await
        .unwrap();
}

mod phase3_items {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "phase3_search_items")]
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

#[derive(Debug, sea_orm::FromQueryResult)]
struct Phase3Hit {
    id: i32,
    description: String,
    score: f32,
    snippet: String,
    snippets: Vec<String>,
    positions: serde_json::Value,
}

async fn live_phase3_select_ext_roundtrip(db: &sea_orm::DatabaseConnection, table: &str) {
    use sea_orm::{DbBackend, EntityTrait, QueryFilter, QuerySelect, QueryTrait};
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::prelude::*;

    assert_eq!(table, "phase3_search_items");

    let select = phase3_items::Entity::find()
        .select_only()
        .column(phase3_items::Column::Id)
        .column(phase3_items::Column::Description)
        .filter(phase3_items::Column::Description.pdb_match_any("running shoes"))
        .pdb_select_score(
            phase3_items::Column::Id,
            "score",
            sea_orm_paradedb::search::ScoreVisibility::PrivateIndex,
        )
        .unwrap()
        .pdb_snippet_as(
            phase3_items::Column::Description,
            "snippet",
            SnippetOptions::default()
                .start_tag("<mark>")
                .end_tag("</mark>")
                .max_num_chars(120),
        )
        .unwrap()
        .pdb_snippets_as(
            phase3_items::Column::Description,
            "snippets",
            SnippetsOptions::default()
                .start_tag("<mark>")
                .end_tag("</mark>")
                .limit(2)
                .offset(0)
                .sort_by(SnippetSortBy::Position),
        )
        .unwrap()
        .pdb_snippet_positions_json_as(
            phase3_items::Column::Description,
            "positions",
            SnippetPositionsOptions::default().limit(2).offset(0),
        )
        .unwrap()
        .pdb_order_by_score_desc_with_tiebreak(
            phase3_items::Column::Id,
            phase3_items::Column::Id,
            10,
        )
        .unwrap()
        .pdb_limit(5)
        .unwrap();

    let stmt = select.clone().build(DbBackend::Postgres);
    let plan = diagnostics::explain_with(
        db,
        stmt,
        ExplainOptions::default().analyze(true).verbose(true),
    )
    .await
    .unwrap();
    assert!(
        plan.uses_paradedb_scan(),
        "expected ParadeDB Custom Scan from ParadeDbSelectExt, got:\n{}",
        plan.text()
    );
    assert!(
        plan.scores_enabled(),
        "expected Scores: true from ParadeDbSelectExt, got:\n{}",
        plan.text()
    );

    let hits = select
        .pdb_into_model_checked::<_, Phase3Hit>(db)
        .await
        .unwrap();
    assert!(!hits.is_empty());
    assert!(hits[0].score > 0.0);
    assert!(hits[0].snippet.contains("<mark>"));
    assert!(!hits[0].snippets.is_empty());
    let positions = decode_snippet_positions(&hits[0].positions).unwrap();
    assert!(!positions.is_empty());
    assert!(hits[0].id > 0);
    assert!(!hits[0].description.is_empty());
}

#[tokio::test]
#[ignore = "requires a live ParadeDB PostgreSQL instance (set PARADEDB_TEST_URL)"]
async fn live_pg17_phase4_explain_pushdown_assertions() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::diagnostics::{self, ExplainFormat, ExplainOptions};
    use sea_orm_paradedb::expr::ParadeDbExpr;
    use sea_orm_paradedb::search;
    use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};

    let db = connect().await;
    let _version = prepare(&db).await;
    let manager = SchemaManager::new(&db);

    let full_table = "phase4_pushdown_items";
    let partial_table = "phase4_partial_items";
    let full_idx = "phase4_pushdown_idx";
    let partial_idx = "phase4_partial_idx";

    for tbl in [full_table, partial_table] {
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{tbl}\" CASCADE"))
            .await
            .unwrap();
        db.execute_unprepared(&format!(
            r#"CREATE TABLE "{tbl}" (
                id INT PRIMARY KEY,
                description TEXT NOT NULL,
                in_stock BOOLEAN NOT NULL
            )"#
        ))
        .await
        .unwrap();
        db.execute_unprepared(&format!(
            r#"INSERT INTO "{tbl}" (id, description, in_stock) VALUES
                (1, 'lightweight running shoes for marathon training', true),
                (2, 'trail running shoes with rugged grip', true),
                (3, 'waterproof hiking boots for winter trails', false),
                (4, 'ergonomic mechanical keyboard for developers', true),
                (5, 'vintage leather boots', false)"#
        ))
        .await
        .unwrap();
    }

    // 1. Full index: assert ParadeDB Base Scan, TopKScanExecState, and Scores: true.
    let create_full = ParadeDbIndex::create(full_idx)
        .on(full_table)
        .key("id")
        .field(
            ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .field(ParadeDbField::col("in_stock"));
    manager.create_paradedb_index(create_full).await.unwrap();
    assert_index_ready(&db, full_idx).await;

    let (lexical_sql, lexical_vals) = Query::select()
        .columns([Alias::new("id"), Alias::new("description")])
        .from(Alias::new(full_table))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
        .build(PostgresQueryBuilder);
    let lexical_stmt =
        Statement::from_sql_and_values(DbBackend::Postgres, lexical_sql, lexical_vals);
    let lexical_plan = diagnostics::explain_with(
        &db,
        lexical_stmt.clone(),
        ExplainOptions::default().analyze(true).verbose(true),
    )
    .await
    .unwrap();
    lexical_plan
        .assert_paradedb_pushdown()
        .expect("lexical search must push down to ParadeDB Base Scan");
    assert!(
        lexical_plan.uses_paradedb_base_scan(),
        "expected ParadeDB Base Scan, got:\n{}",
        lexical_plan.text()
    );

    let json_plan = diagnostics::explain_with(
        &db,
        lexical_stmt.clone(),
        ExplainOptions::default()
            .verbose(true)
            .format(ExplainFormat::Json),
    )
    .await
    .unwrap();
    json_plan
        .assert_paradedb_pushdown()
        .expect("JSON EXPLAIN must also report ParadeDB Base Scan pushdown");
    assert!(
        json_plan.uses_paradedb_base_scan(),
        "expected JSON ParadeDB Base Scan, got:\n{}",
        json_plan.text()
    );

    let (topk_sql, topk_vals) = Query::select()
        .column(Alias::new("id"))
        .expr_as(search::score(Alias::new("id")), Alias::new("score"))
        .from(Alias::new(full_table))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
        .order_by_expr(search::score(Alias::new("id")), sea_query::Order::Desc)
        .order_by(Alias::new("id"), sea_query::Order::Asc)
        .limit(5)
        .build(PostgresQueryBuilder);
    let topk_stmt = Statement::from_sql_and_values(DbBackend::Postgres, topk_sql, topk_vals);
    let topk_plan = diagnostics::explain_with(
        &db,
        topk_stmt.clone(),
        ExplainOptions::default().analyze(true).verbose(true),
    )
    .await
    .unwrap();
    topk_plan
        .assert_top_k_pushdown()
        .expect("Top-K BM25 query must use TopKScanExecState");
    topk_plan
        .assert_scores_enabled()
        .expect("Top-K BM25 query must report Scores: true");

    let json_topk_plan = diagnostics::explain_with(
        &db,
        topk_stmt,
        ExplainOptions::default()
            .verbose(true)
            .format(ExplainFormat::Json),
    )
    .await
    .unwrap();
    json_topk_plan
        .assert_top_k_pushdown()
        .expect("JSON EXPLAIN must report Top-K pushdown");
    json_topk_plan
        .assert_scores_enabled()
        .expect("JSON EXPLAIN must report Scores: true");

    // 2. Partial index: repeating WHERE in_stock = true pushes down; omitting it falls back to Seq Scan.
    let create_partial = ParadeDbIndex::create(partial_idx)
        .on(partial_table)
        .key("id")
        .field(
            ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            )),
        )
        .and_where(Expr::col(Alias::new("in_stock")).eq(true));
    manager.create_paradedb_index(create_partial).await.unwrap();
    assert_index_ready(&db, partial_idx).await;

    let (matching_sql, matching_vals) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new(partial_table))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
        .and_where(Expr::col(Alias::new("in_stock")).eq(true))
        .build(PostgresQueryBuilder);
    let matching_stmt =
        Statement::from_sql_and_values(DbBackend::Postgres, matching_sql, matching_vals);
    let matching_plan =
        diagnostics::explain_with(&db, matching_stmt, ExplainOptions::default().verbose(true))
            .await
            .unwrap();
    matching_plan
        .assert_paradedb_pushdown()
        .expect("partial-index query repeating WHERE in_stock = true must push down");

    let (missing_pred_sql, missing_pred_vals) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new(partial_table))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
        .build(PostgresQueryBuilder);
    let missing_pred_stmt =
        Statement::from_sql_and_values(DbBackend::Postgres, missing_pred_sql, missing_pred_vals);
    let missing_pred_plan = diagnostics::explain_with(
        &db,
        missing_pred_stmt,
        ExplainOptions::default().verbose(true),
    )
    .await
    .unwrap();
    assert!(
        missing_pred_plan.assert_paradedb_pushdown().is_err(),
        "partial-index query omitting WHERE in_stock = true must NOT push down, got:\n{}",
        missing_pred_plan.text()
    );
    assert!(
        missing_pred_plan.uses_seq_scan(),
        "expected Seq Scan fallback when partial-index predicate is omitted, got:\n{}",
        missing_pred_plan.text()
    );

    manager.drop_paradedb_index(full_idx, true).await.unwrap();
    manager
        .drop_paradedb_index(partial_idx, true)
        .await
        .unwrap();
    db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{full_table}\" CASCADE"))
        .await
        .unwrap();
    db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{partial_table}\" CASCADE"))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires live ParadeDB PG17 instance (set PARADEDB_TEST_URL)"]
async fn live_phase5_facets_and_aggregates() {
    use sea_orm::{DbBackend, FromQueryResult};
    use sea_orm_paradedb::agg::{self, Agg, AggregateVisibility};
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::expr::ParadeDbExpr;
    use sea_orm_paradedb::search;
    use sea_query::{Alias, Expr, Order, PostgresQueryBuilder, Query};

    let db = connect().await;
    let _version = prepare(&db).await;
    let table = "p5_live_facets_items";
    let idx = "p5_live_facets_items_idx";

    with_cleanup(&db, &[idx], &[table], async {
        let manager = SchemaManager::new(&db);
        reset_items_table(&db, table).await;
        manager.drop_paradedb_index(idx, true).await.unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(idx)
                    .on(table)
                    .key("id")
                    .field(
                        ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                            SimpleOptions::default().stemmer("english"),
                        )),
                    )
                    .field(
                        ParadeDbField::col("category")
                            .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
                    )
                    .field(ParadeDbField::col("rating")),
            )
            .await
            .unwrap();
        assert_index_ready(&db, idx).await;

        // 1. Standalone pdb.agg($1::jsonb) with ParadeDB predicate -> ParadeDB Aggregate Scan
        let agg_expr = agg::try_agg(
            Agg::terms("category").size(10),
            AggregateVisibility::Transaction,
        )
        .unwrap()
        .try_into_expr()
        .unwrap();
        let (agg_sql, agg_vals) = Query::select()
            .expr_as(agg_expr, Alias::new("category_facets"))
            .from(Alias::new(table))
            .and_where(Expr::col(Alias::new("id")).pdb_search(search::all()))
            .build(PostgresQueryBuilder);
        let agg_stmt = Statement::from_sql_and_values(DbBackend::Postgres, agg_sql, agg_vals);
        let agg_row = db
            .query_one_raw(agg_stmt.clone())
            .await
            .unwrap()
            .expect("standalone pdb.agg returned no row");
        let facets_json: serde_json::Value = agg_row.try_get("", "category_facets").unwrap();
        assert!(
            facets_json.get("buckets").is_some(),
            "expected buckets in facets={facets_json}"
        );
        let agg_plan = diagnostics::explain_with(
            &db,
            agg_stmt,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        agg_plan
            .assert_paradedb_pushdown()
            .expect("standalone pdb.agg EXPLAIN pushdown failed");
        agg_plan
            .assert_paradedb_aggregate_scan()
            .expect("standalone pdb.agg expected ParadeDB Aggregate Scan");

        // 2. Window facets pdb.agg(...) OVER () -> ParadeDB Base Scan
        let total_over = agg::try_agg(Agg::filter_all(), AggregateVisibility::Transaction)
            .unwrap()
            .try_over()
            .unwrap();
        let cats_over = agg::try_agg(
            Agg::terms("category").size(10),
            AggregateVisibility::Transaction,
        )
        .unwrap()
        .try_over()
        .unwrap();
        let (win_sql, win_vals) = Query::select()
            .column(Alias::new("id"))
            .expr_as(total_over, Alias::new("total_count"))
            .expr_as(cats_over, Alias::new("category_facets"))
            .from(Alias::new(table))
            .and_where(Expr::col(Alias::new("id")).pdb_search(search::all()))
            .order_by(Alias::new("rating"), Order::Desc)
            .order_by(Alias::new("id"), Order::Asc)
            .limit(2)
            .build(PostgresQueryBuilder);
        let win_stmt = Statement::from_sql_and_values(DbBackend::Postgres, win_sql, win_vals);
        let win_rows = db.query_all_raw(win_stmt.clone()).await.unwrap();
        assert_eq!(win_rows.len(), 2, "expected 2 window facet rows");
        let win_plan = diagnostics::explain_with(
            &db,
            win_stmt,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        win_plan
            .assert_paradedb_pushdown()
            .expect("window facet EXPLAIN pushdown failed");
        assert!(
            win_plan.uses_paradedb_base_scan(),
            "window facets should push down as ParadeDB Base Scan:\n{}",
            win_plan.text()
        );

        // 3. Grouped cross-group facet with pdb.combine_agg(pdb.agg(...)) OVER () + EXPLAIN
        let combine_over = agg::combine_agg(
            agg::try_agg(Agg::value_count("id"), AggregateVisibility::Transaction).unwrap(),
        )
        .unwrap()
        .try_over()
        .unwrap();
        let (grp_sql, grp_vals) = Query::select()
            .column(Alias::new("category"))
            .expr_as(combine_over, Alias::new("total"))
            .from(Alias::new(table))
            .and_where(Expr::col(Alias::new("id")).pdb_search(search::all()))
            .group_by_col(Alias::new("category"))
            .build(PostgresQueryBuilder);
        #[derive(Debug, FromQueryResult)]
        struct GroupFacetRow {
            category: String,
            total: serde_json::Value,
        }
        let grp_stmt = Statement::from_sql_and_values(DbBackend::Postgres, grp_sql, grp_vals);
        let grp_rows = GroupFacetRow::find_by_statement(grp_stmt.clone())
            .all(&db)
            .await
            .unwrap();
        assert_eq!(grp_rows.len(), 2, "expected 2 categories: {grp_rows:?}");
        assert!(
            grp_rows
                .iter()
                .all(|r| !r.category.is_empty() && r.total.get("value").is_some()),
            "unexpected grouped facet rows: {grp_rows:?}"
        );
        let grp_plan = diagnostics::explain_with(
            &db,
            grp_stmt,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        grp_plan
            .assert_paradedb_pushdown()
            .expect("combine_agg EXPLAIN pushdown failed");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB PG17 instance (set PARADEDB_TEST_URL)"]
async fn live_phase5_json_metadata_facets() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::agg::{self, Agg, AggregateVisibility};
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::expr::ParadeDbExpr;
    use sea_orm_paradedb::search;
    use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};

    let db = connect().await;
    let _version = prepare(&db).await;
    let table = "p5_live_json_facets_items";
    let idx = "p5_live_json_facets_items_idx";

    with_cleanup(&db, &[idx], &[table], async {
        let manager = SchemaManager::new(&db);
        reset_items_table(&db, table).await;
        manager.drop_paradedb_index(idx, true).await.unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(idx)
                    .on(table)
                    .key("id")
                    .field(
                        ParadeDbField::col("metadata")
                            .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
                    )
                    .field(ParadeDbField::col("rating")),
            )
            .await
            .unwrap();
        assert_index_ready(&db, idx).await;

        let color_agg = agg::try_agg(
            Agg::terms("metadata.color").size(10),
            AggregateVisibility::Transaction,
        )
        .unwrap()
        .try_into_expr()
        .unwrap();
        let (sql, vals) = Query::select()
            .expr_as(color_agg, Alias::new("color_facets"))
            .from(Alias::new(table))
            .and_where(Expr::col(Alias::new("id")).pdb_search(search::all()))
            .build(PostgresQueryBuilder);
        let stmt = Statement::from_sql_and_values(DbBackend::Postgres, sql, vals);
        let row = db
            .query_one_raw(stmt.clone())
            .await
            .unwrap()
            .expect("JSON metadata.color facet returned no row");
        let facets_json: serde_json::Value = row.try_get("", "color_facets").unwrap();
        let buckets = facets_json
            .get("buckets")
            .and_then(|v| v.as_array())
            .expect("expected buckets array in JSON metadata.color facets");
        assert!(
            !buckets.is_empty(),
            "expected non-empty metadata.color buckets: {facets_json}"
        );

        let plan = diagnostics::explain_with(
            &db,
            stmt,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        plan.assert_paradedb_pushdown()
            .expect("JSON metadata.color facet EXPLAIN pushdown failed");
        plan.assert_paradedb_aggregate_scan()
            .expect("JSON metadata.color facet expected ParadeDB Aggregate Scan");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB PG17 instance (set PARADEDB_TEST_URL)"]
async fn live_phase5_native_count_pdb_all_explain() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::expr::ParadeDbExpr;
    use sea_orm_paradedb::search;
    use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};

    let db = connect().await;
    let _version = prepare(&db).await;
    let table = "p5_live_count_all_items";
    let idx = "p5_live_count_all_items_idx";

    with_cleanup(&db, &[idx], &[table], async {
        let manager = SchemaManager::new(&db);
        reset_items_table(&db, table).await;
        manager.drop_paradedb_index(idx, true).await.unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(idx)
                    .on(table)
                    .key("id")
                    .field(ParadeDbField::col("rating")),
            )
            .await
            .unwrap();
        assert_index_ready(&db, idx).await;

        let (sql, vals) = Query::select()
            .expr_as(Expr::cust("COUNT(*)"), Alias::new("total_rows"))
            .from(Alias::new(table))
            .and_where(Expr::col(Alias::new("id")).pdb_search(search::all()))
            .build(PostgresQueryBuilder);
        let stmt = Statement::from_sql_and_values(DbBackend::Postgres, sql, vals);
        let row = db
            .query_one_raw(stmt.clone())
            .await
            .unwrap()
            .expect("COUNT(*) + pdb.all() returned no row");
        let count: i64 = row.try_get("", "total_rows").unwrap();
        assert!(count >= 3, "expected >= 3 rows from fixture, got {count}");

        let plan = diagnostics::explain_with(
            &db,
            stmt,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        plan.assert_paradedb_pushdown()
            .expect("native COUNT(*) + pdb.all() EXPLAIN pushdown failed");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB PG17 instance (set PARADEDB_TEST_URL)"]
async fn live_phase5_vector_ann_and_distance_threshold() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::indexing::VectorField;
    use sea_orm_paradedb::vector::{self, UnfilteredAnnShape};
    use sea_query::{Alias, PostgresQueryBuilder};

    let db = connect().await;
    let _version = prepare(&db).await;
    let table = "p5_live_vector_items";
    let idx = "p5_live_vector_items_idx";

    with_cleanup(&db, &[idx], &[table], async {
        let manager = SchemaManager::new(&db);
        reset_items_table(&db, table).await;
        manager.drop_paradedb_index(idx, true).await.unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(idx)
                    .on(table)
                    .key("id")
                    .field(
                        ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                            SimpleOptions::default().stemmer("english"),
                        )),
                    )
                    .vector(VectorField::col("embedding", VectorMetric::Cosine)),
            )
            .await
            .unwrap();
        assert_index_ready(&db, idx).await;

        let query_vec = vec![1.0_f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];

        // Shape A: unfiltered ANN with no WHERE + EXPLAIN Top-K pushdown assertion
        let shape_a = vector::unfiltered_ann_select(
            Alias::new(table),
            Alias::new("id"),
            Alias::new("embedding"),
            VectorMetric::Cosine,
            query_vec.clone(),
            UnfilteredAnnShape::NoWhere,
            3,
        )
        .unwrap();
        let (sql_a, vals_a) = shape_a.build(PostgresQueryBuilder);
        let stmt_a = Statement::from_sql_and_values(DbBackend::Postgres, sql_a, vals_a);
        let rows_a = db.query_all_raw(stmt_a.clone()).await.unwrap();
        assert_eq!(rows_a.len(), 3, "Shape A expected 3 rows");
        let top_id_a: i32 = rows_a[0].try_get("", "id").unwrap();
        assert_eq!(
            top_id_a, 1,
            "Shape A exact matching vector row 1 must rank first"
        );
        let plan_a = diagnostics::explain_with(
            &db,
            stmt_a,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        plan_a
            .assert_top_k_pushdown()
            .expect("Shape A ANN EXPLAIN Top-K pushdown failed");

        // Shape B: unfiltered ANN with WHERE id @@@ pdb.all() + EXPLAIN Top-K pushdown assertion
        let shape_b = vector::unfiltered_ann_select(
            Alias::new(table),
            Alias::new("id"),
            Alias::new("embedding"),
            VectorMetric::Cosine,
            query_vec,
            UnfilteredAnnShape::PdbAll,
            3,
        )
        .unwrap();
        let (sql_b, vals_b) = shape_b.clone().build(PostgresQueryBuilder);
        let stmt_b = Statement::from_sql_and_values(DbBackend::Postgres, sql_b, vals_b);
        let rows_b = db.query_all_raw(stmt_b.clone()).await.unwrap();
        assert_eq!(rows_b.len(), 3, "Shape B expected 3 rows");
        let top_id_b: i32 = rows_b[0].try_get("", "id").unwrap();
        assert_eq!(top_id_b, 1, "Shape B expected id=1 first");
        let plan_b = diagnostics::explain_with(
            &db,
            stmt_b,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        plan_b
            .assert_top_k_pushdown()
            .expect("Shape B ANN EXPLAIN Top-K pushdown failed");

        // Outer-query distance threshold with re-applied ORDER BY distance ASC
        let outer = vector::filter_distance_threshold(shape_b, "distance", 0.05, true).unwrap();
        let (outer_sql, outer_vals) = outer.build(PostgresQueryBuilder);
        let outer_rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                outer_sql,
                outer_vals,
            ))
            .await
            .unwrap();
        assert!(
            !outer_rows.is_empty(),
            "expected at least one row within distance threshold 0.05"
        );
        let mut prev_dist = f64::NEG_INFINITY;
        for row in &outer_rows {
            let d: f64 = row.try_get("", "distance").unwrap();
            assert!(d <= 0.05, "distance {d} exceeded threshold 0.05");
            assert!(
                d >= prev_dist,
                "outer distances must be ascending: {prev_dist} -> {d}"
            );
            prev_dist = d;
        }
    })
    .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB PG17 instance (set PARADEDB_TEST_URL)"]
async fn live_phase5_hybrid_rrf_explain_and_ranking() {
    use sea_orm::{DbBackend, FromQueryResult};
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::hybrid::{self, RrfBranch, execute_rrf};
    use sea_orm_paradedb::indexing::VectorField;
    use sea_orm_paradedb::vector::{self, UnfilteredAnnShape};
    use sea_query::{Alias, PostgresQueryBuilder};

    let db = connect().await;
    let _version = prepare(&db).await;
    let table = "p5_live_hybrid_items";
    let idx = "p5_live_hybrid_items_idx";

    with_cleanup(&db, &[idx], &[table], async {
        let manager = SchemaManager::new(&db);
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{table}\" CASCADE"))
            .await
            .unwrap();
        db.execute_unprepared(&format!(
            "CREATE TABLE \"{table}\" (
                id SERIAL PRIMARY KEY,
                description TEXT NOT NULL,
                embedding pdb.vector(4) NOT NULL
            )"
        ))
        .await
        .unwrap();
        // Row 1 is the closest vector (keyboard), Row 2 is 2nd-closest vector AND #1 BM25 match (running shoes),
        // Row 3 is far vector with partial BM25 match (running socks).
        db.execute_unprepared(&format!(
            "INSERT INTO \"{table}\" (description, embedding) VALUES
                ('Ergonomic metal keyboard', '[1.0, 0.2, 0.1, 0.0]'),
                ('Sleek running shoes', '[0.95, 0.25, 0.15, 0.0]'),
                ('Trail running socks', '[0.1, 0.9, 0.2, 0.0]')"
        ))
        .await
        .unwrap();

        manager.drop_paradedb_index(idx, true).await.unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(idx)
                    .on(table)
                    .key("id")
                    .field(
                        ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
                            SimpleOptions::default().stemmer("english"),
                        )),
                    )
                    .vector(VectorField::col("embedding", VectorMetric::Cosine)),
            )
            .await
            .unwrap();
        assert_index_ready(&db, idx).await;

        let query_vec = vec![1.0_f32, 0.2, 0.1, 0.0];

        // Vector-only ranks the nearest keyboard (id=1) first.
        let vec_only = vector::unfiltered_ann_select(
            Alias::new(table),
            Alias::new("id"),
            Alias::new("embedding"),
            VectorMetric::Cosine,
            query_vec.clone(),
            UnfilteredAnnShape::PdbAll,
            3,
        )
        .unwrap();
        let (vec_sql, vec_vals) = vec_only.build(PostgresQueryBuilder);
        let vec_rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                vec_sql,
                vec_vals,
            ))
            .await
            .unwrap();
        let vec_top_id: i32 = vec_rows[0].try_get("", "id").unwrap();
        assert_eq!(
            vec_top_id, 1,
            "vector-only branch should rank keyboard (id=1) first"
        );

        #[derive(Debug, FromQueryResult)]
        struct HybridHit {
            id: i32,
            description: String,
            score: f64,
        }
        let make_rrf = || {
            hybrid::rrf()
                .from(Alias::new(table))
                .key(Alias::new("id"))
                .column(Alias::new("description"))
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
                .limit(3)
        };
        let hits: Vec<HybridHit> = execute_rrf(&db, make_rrf()).await.unwrap();
        assert!(hits.len() >= 2, "expected fused hits: {hits:?}");
        assert_eq!(
            hits[0].description, "Sleek running shoes",
            "hybrid RRF must fuse text + vector and outrank keyboard: {hits:?}"
        );
        assert_ne!(
            hits[0].id, vec_top_id,
            "hybrid RRF must change rank order versus vector-only branch"
        );
        assert!(
            hits[0].score > 0.02,
            "fused score must include non-zero numeric text weight (~0.0164 + ~0.0113), got {}",
            hits[0].score
        );

        // Verify EXPLAIN shows TopKScanExecState on BOTH text and vector branches
        let (rrf_sql, rrf_vals) = make_rrf().build_sql().unwrap();
        let explain = diagnostics::explain_with(
            &db,
            Statement::from_sql_and_values(DbBackend::Postgres, rrf_sql, rrf_vals),
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        explain
            .assert_top_k_scan_count(2)
            .expect("expected TopKScanExecState on both BM25 and vector branches");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB PG17 instance (set PARADEDB_TEST_URL)"]
async fn live_phase5_join_pushdown_and_explain() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::expr::ParadeDbExpr;
    use sea_orm_paradedb::join::{self, JoinPushdown, JoinScoreOrder, JoinType};
    use sea_query::{Alias, Expr, Order, PostgresQueryBuilder, Query};

    let db = connect().await;
    let _version = prepare(&db).await;
    let items_tbl = "p5_live_join_items";
    let brands_tbl = "p5_live_join_brands";
    let items_idx = "p5_live_join_items_idx";
    let brands_idx = "p5_live_join_brands_idx";

    with_cleanup(&db, &[items_idx, brands_idx], &[items_tbl, brands_tbl], async {
        let manager = SchemaManager::new(&db);
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{items_tbl}\" CASCADE"))
            .await
            .unwrap();
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{brands_tbl}\" CASCADE"))
            .await
            .unwrap();
        db.execute_unprepared(&format!(
            "CREATE TABLE \"{brands_tbl}\" (id SERIAL PRIMARY KEY, name TEXT NOT NULL)"
        ))
        .await
        .unwrap();
        db.execute_unprepared(&format!(
            "CREATE TABLE \"{items_tbl}\" (id SERIAL PRIMARY KEY, brand_id INTEGER NOT NULL, description TEXT NOT NULL)"
        ))
        .await
        .unwrap();
        db.execute_unprepared(&format!(
            "INSERT INTO \"{brands_tbl}\" (name) VALUES ('Acme Athletics'), ('KeyCorp')"
        ))
        .await
        .unwrap();
        db.execute_unprepared(&format!(
            "INSERT INTO \"{items_tbl}\" (brand_id, description) VALUES
                (1, 'Sleek running shoes'),
                (2, 'Ergonomic metal keyboard')"
        ))
        .await
        .unwrap();

        manager.drop_paradedb_index(brands_idx, true).await.unwrap();
        manager.drop_paradedb_index(items_idx, true).await.unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(brands_idx)
                    .on(brands_tbl)
                    .key("id")
                    .field(
                        ParadeDbField::col("name")
                            .with_tokenizer(Tokenizer::simple(SimpleOptions::default())),
                    ),
            )
            .await
            .unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(items_idx)
                    .on(items_tbl)
                    .key("id")
                    .field(ParadeDbField::col("brand_id"))
                    .field(
                        ParadeDbField::col("description")
                            .with_tokenizer(Tokenizer::simple(SimpleOptions::default())),
                    ),
            )
            .await
            .unwrap();
        assert_index_ready(&db, brands_idx).await;
        assert_index_ready(&db, items_idx).await;

        // 1. INNER JOIN with ParadeDB predicates on BOTH tables -> ParadeDB Join Scan
        let combined = join::score_sum(
            (Alias::new(items_tbl), Alias::new("id")),
            (Alias::new(brands_tbl), Alias::new("id")),
        );
        let mut inner_q = Query::select();
        inner_q
            .column((Alias::new(items_tbl), Alias::new("id")))
            .expr_as(combined.clone(), Alias::new("score"))
            .from(Alias::new(items_tbl))
            .inner_join(
                Alias::new(brands_tbl),
                Expr::col((Alias::new(items_tbl), Alias::new("brand_id")))
                    .equals((Alias::new(brands_tbl), Alias::new("id"))),
            )
            .and_where(
                Expr::col((Alias::new(items_tbl), Alias::new("description")))
                    .pdb_match_any("running shoes"),
            )
            .and_where(
                Expr::col((Alias::new(brands_tbl), Alias::new("name"))).pdb_match_any("acme"),
            )
            .order_by_expr(combined, Order::Desc)
            .order_by((Alias::new(items_tbl), Alias::new("id")), Order::Asc)
            .limit(5);

        let inner_jp = JoinPushdown::new()
            .table(items_tbl)
            .table(brands_tbl)
            .join_type(JoinType::Inner)
            .join_key(items_tbl, "brand_id", brands_tbl, "id")
            .score_order(JoinScoreOrder {
                terms: vec![
                    (items_tbl.into(), "id".into(), 1.0),
                    (brands_tbl.into(), "id".into(), 1.0),
                ],
                outer_coalesce: false,
            })
            .limit(5);
        inner_jp.validate_select(&inner_q).unwrap();

        let (inner_sql, inner_vals) = inner_q.build(PostgresQueryBuilder);
        let inner_stmt = Statement::from_sql_and_values(DbBackend::Postgres, inner_sql, inner_vals);
        let inner_rows = db.query_all_raw(inner_stmt.clone()).await.unwrap();
        assert_eq!(inner_rows.len(), 1);
        let inner_plan = diagnostics::explain_with(
            &db,
            inner_stmt,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        assert!(
            inner_plan.uses_paradedb_join_scan(),
            "expected ParadeDB Join Scan for INNER JOIN with predicates on both tables:\n{}",
            inner_plan.text()
        );

        // 2. LEFT JOIN with ParadeDB predicates on both tables executes cleanly
        let outer_combined = join::outer_score_sum(
            (Alias::new(items_tbl), Alias::new("id")),
            (Alias::new(brands_tbl), Alias::new("id")),
        );
        let mut left_q = Query::select();
        left_q
            .column((Alias::new(items_tbl), Alias::new("id")))
            .expr_as(outer_combined.clone(), Alias::new("score"))
            .from(Alias::new(items_tbl))
            .left_join(
                Alias::new(brands_tbl),
                Expr::col((Alias::new(items_tbl), Alias::new("brand_id")))
                    .equals((Alias::new(brands_tbl), Alias::new("id"))),
            )
            .and_where(
                Expr::col((Alias::new(items_tbl), Alias::new("description")))
                    .pdb_match_any("running shoes"),
            )
            .and_where(
                Expr::col((Alias::new(brands_tbl), Alias::new("name"))).pdb_match_any("acme"),
            )
            .order_by_expr(outer_combined, Order::Desc)
            .order_by((Alias::new(items_tbl), Alias::new("id")), Order::Asc)
            .limit(5);
        let (left_sql, left_vals) = left_q.build(PostgresQueryBuilder);
        let left_rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                left_sql,
                left_vals,
            ))
            .await
            .unwrap();
        assert_eq!(left_rows.len(), 1);
    })
    .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB PG17 instance (set PARADEDB_TEST_URL)"]
async fn live_phase5_vector_join_order_by() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::expr::ParadeDbExpr;
    use sea_orm_paradedb::join::{self, JoinPushdown, JoinType, JoinVectorOrder};
    use sea_orm_paradedb::vector;
    use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};

    let db = connect().await;
    let _version = prepare(&db).await;
    let items_tbl = "p5_live_vec_join_items";
    let brands_tbl = "p5_live_vec_join_brands";
    let items_idx = "p5_live_vec_join_items_idx";
    let brands_idx = "p5_live_vec_join_brands_idx";

    with_cleanup(
        &db,
        &[items_idx, brands_idx],
        &[items_tbl, brands_tbl],
        async {
            let manager = SchemaManager::new(&db);
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{items_tbl}\" CASCADE"))
                .await
                .unwrap();
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{brands_tbl}\" CASCADE"))
                .await
                .unwrap();
            db.execute_unprepared(&format!(
                "CREATE TABLE \"{brands_tbl}\" (id SERIAL PRIMARY KEY, name TEXT NOT NULL)"
            ))
            .await
            .unwrap();
            db.execute_unprepared(&format!(
                "CREATE TABLE \"{items_tbl}\" (
                id SERIAL PRIMARY KEY,
                brand_id INTEGER NOT NULL,
                description TEXT NOT NULL,
                embedding pdb.vector(4) NOT NULL
            )"
            ))
            .await
            .unwrap();
            db.execute_unprepared(&format!(
                "INSERT INTO \"{brands_tbl}\" (name) VALUES ('Acme Athletics'), ('KeyCorp')"
            ))
            .await
            .unwrap();
            db.execute_unprepared(&format!(
                "INSERT INTO \"{items_tbl}\" (brand_id, description, embedding) VALUES
                (1, 'Trail running socks', '[0.1, 0.9, 0.2, 0.0]'),
                (1, 'Sleek running shoes', '[1.0, 0.2, 0.1, 0.0]'),
                (2, 'Ergonomic metal keyboard', '[0.99, 0.2, 0.1, 0.0]')"
            ))
            .await
            .unwrap();

            manager.drop_paradedb_index(brands_idx, true).await.unwrap();
            manager.drop_paradedb_index(items_idx, true).await.unwrap();
            manager
                .create_paradedb_index(
                    ParadeDbIndex::create(brands_idx)
                        .on(brands_tbl)
                        .key("id")
                        .field(
                            ParadeDbField::col("name")
                                .with_tokenizer(Tokenizer::simple(SimpleOptions::default())),
                        ),
                )
                .await
                .unwrap();
            manager
                .create_paradedb_index(
                    ParadeDbIndex::create(items_idx)
                        .on(items_tbl)
                        .key("id")
                        .field(ParadeDbField::col("brand_id"))
                        .field(
                            ParadeDbField::col("description")
                                .with_tokenizer(Tokenizer::simple(SimpleOptions::default())),
                        )
                        .vector(VectorField::col("embedding", VectorMetric::Cosine)),
                )
                .await
                .unwrap();
            assert_index_ready(&db, brands_idx).await;
            assert_index_ready(&db, items_idx).await;

            let query_vec = vec![1.0_f32, 0.2, 0.1, 0.0];
            let dist = vector::cosine_distance(
                (Alias::new(items_tbl), Alias::new("embedding")),
                query_vec,
            )
            .unwrap();

            let mut vec_join = Query::select();
            vec_join
                .column((Alias::new(items_tbl), Alias::new("id")))
                .column((Alias::new(items_tbl), Alias::new("description")))
                .from(Alias::new(items_tbl))
                .inner_join(
                    Alias::new(brands_tbl),
                    Expr::col((Alias::new(items_tbl), Alias::new("brand_id")))
                        .equals((Alias::new(brands_tbl), Alias::new("id"))),
                )
                .and_where(
                    Expr::col((Alias::new(brands_tbl), Alias::new("name"))).pdb_match_any("acme"),
                );
            vector::order_by_distance(
                &mut vec_join,
                dist,
                [(Alias::new(items_tbl), Alias::new("id"))],
                5,
            )
            .unwrap();

            let jp = JoinPushdown::new()
                .table(items_tbl)
                .table(brands_tbl)
                .join_type(JoinType::Inner)
                .join_key(items_tbl, "brand_id", brands_tbl, "id")
                .vector_order(JoinVectorOrder {
                    table: items_tbl.into(),
                    column: "embedding".into(),
                    metric: VectorMetric::Cosine,
                    tiebreakers: vec![(items_tbl.into(), "id".into())],
                })
                .limit(5);
            jp.validate_select(&vec_join).unwrap();
            join::require_limit(&vec_join).unwrap();

            let (sql, vals) = vec_join.build(PostgresQueryBuilder);
            let stmt = Statement::from_sql_and_values(DbBackend::Postgres, sql, vals);
            let rows = db.query_all_raw(stmt.clone()).await.unwrap();
            assert_eq!(rows.len(), 2, "expected 2 Acme items");
            let top_desc: String = rows[0].try_get("", "description").unwrap();
            assert_eq!(
                top_desc, "Sleek running shoes",
                "nearest Acme vector item must rank first"
            );

            let plan = diagnostics::explain_with(
                &db,
                stmt,
                ExplainOptions::default().analyze(true).verbose(true),
            )
            .await
            .unwrap();
            plan.assert_paradedb_pushdown()
                .expect("vector join ORDER BY EXPLAIN pushdown failed");
        },
    )
    .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB PG17 instance (set PARADEDB_TEST_URL)"]
async fn live_phase5_semi_and_anti_joins() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::diagnostics::{self, ExplainOptions};
    use sea_orm_paradedb::expr::ParadeDbExpr;
    use sea_orm_paradedb::join::{self, JoinPushdown, JoinType};
    use sea_query::{Alias, Expr, Order, PostgresQueryBuilder, Query};

    let db = connect().await;
    let _version = prepare(&db).await;
    let items_tbl = "p5_live_semi_items";
    let brands_tbl = "p5_live_semi_brands";
    let items_idx = "p5_live_semi_items_idx";
    let brands_idx = "p5_live_semi_brands_idx";

    with_cleanup(&db, &[items_idx, brands_idx], &[items_tbl, brands_tbl], async {
        let manager = SchemaManager::new(&db);
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{items_tbl}\" CASCADE"))
            .await
            .unwrap();
        db.execute_unprepared(&format!("DROP TABLE IF EXISTS \"{brands_tbl}\" CASCADE"))
            .await
            .unwrap();
        db.execute_unprepared(&format!(
            "CREATE TABLE \"{brands_tbl}\" (id SERIAL PRIMARY KEY, name TEXT NOT NULL)"
        ))
        .await
        .unwrap();
        db.execute_unprepared(&format!(
            "CREATE TABLE \"{items_tbl}\" (id SERIAL PRIMARY KEY, brand_id INTEGER NOT NULL, description TEXT NOT NULL)"
        ))
        .await
        .unwrap();
        db.execute_unprepared(&format!(
            "INSERT INTO \"{brands_tbl}\" (name) VALUES ('Acme Athletics'), ('KeyCorp')"
        ))
        .await
        .unwrap();
        db.execute_unprepared(&format!(
            "INSERT INTO \"{items_tbl}\" (brand_id, description) VALUES
                (1, 'Sleek running shoes'),
                (2, 'Ergonomic running keyboard')"
        ))
        .await
        .unwrap();

        manager.drop_paradedb_index(brands_idx, true).await.unwrap();
        manager.drop_paradedb_index(items_idx, true).await.unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(brands_idx)
                    .on(brands_tbl)
                    .key("id")
                    .field(
                        ParadeDbField::col("name")
                            .with_tokenizer(Tokenizer::simple(SimpleOptions::default())),
                    ),
            )
            .await
            .unwrap();
        manager
            .create_paradedb_index(
                ParadeDbIndex::create(items_idx)
                    .on(items_tbl)
                    .key("id")
                    .field(ParadeDbField::col("brand_id"))
                    .field(
                        ParadeDbField::col("description")
                            .with_tokenizer(Tokenizer::simple(SimpleOptions::default())),
                    ),
            )
            .await
            .unwrap();
        assert_index_ready(&db, brands_idx).await;
        assert_index_ready(&db, items_idx).await;

        // 1. SEMI join via IN (SELECT ...)
        let mut sub_in = Query::select();
        sub_in
            .column(Alias::new("id"))
            .from(Alias::new(brands_tbl))
            .and_where(Expr::col(Alias::new("name")).pdb_match_any("acme"));

        let mut semi_in_q = Query::select();
        semi_in_q
            .column((Alias::new(items_tbl), Alias::new("id")))
            .column((Alias::new(items_tbl), Alias::new("description")))
            .from(Alias::new(items_tbl))
            .and_where(
                Expr::col((Alias::new(items_tbl), Alias::new("description")))
                    .pdb_match_any("running"),
            )
            .and_where(join::semi_in(
                (Alias::new(items_tbl), Alias::new("brand_id")),
                sub_in,
            ))
            .order_by((Alias::new(items_tbl), Alias::new("id")), Order::Asc)
            .limit(5);

        let semi_jp = JoinPushdown::new()
            .table(items_tbl)
            .table(brands_tbl)
            .join_type(JoinType::Semi)
            .join_key(items_tbl, "brand_id", brands_tbl, "id")
            .limit(5);
        semi_jp.validate_select(&semi_in_q).unwrap();
        join::require_limit(&semi_in_q).unwrap();

        let (semi_sql, semi_vals) = semi_in_q.build(PostgresQueryBuilder);
        let semi_stmt = Statement::from_sql_and_values(DbBackend::Postgres, semi_sql, semi_vals);
        let semi_rows = db.query_all_raw(semi_stmt.clone()).await.unwrap();
        assert_eq!(semi_rows.len(), 1, "SEMI IN join should match only Acme item");
        let desc: String = semi_rows[0].try_get("", "description").unwrap();
        assert_eq!(desc, "Sleek running shoes");

        let semi_plan = diagnostics::explain_with(
            &db,
            semi_stmt,
            ExplainOptions::default().analyze(true).verbose(true),
        )
        .await
        .unwrap();
        semi_plan
            .assert_paradedb_pushdown()
            .expect("SEMI IN join EXPLAIN pushdown failed");

        // 2. SEMI join via EXISTS (SELECT ...)
        let mut sub_exists = Query::select();
        sub_exists
            .expr(Expr::val(1))
            .from(Alias::new(brands_tbl))
            .and_where(
                Expr::col((Alias::new(brands_tbl), Alias::new("id")))
                    .equals((Alias::new(items_tbl), Alias::new("brand_id"))),
            )
            .and_where(
                Expr::col((Alias::new(brands_tbl), Alias::new("name"))).pdb_match_any("acme"),
            );

        let mut semi_exists_q = Query::select();
        semi_exists_q
            .column((Alias::new(items_tbl), Alias::new("id")))
            .from(Alias::new(items_tbl))
            .and_where(
                Expr::col((Alias::new(items_tbl), Alias::new("description")))
                    .pdb_match_any("running"),
            )
            .and_where(join::semi_exists(sub_exists))
            .order_by((Alias::new(items_tbl), Alias::new("id")), Order::Asc)
            .limit(5);
        semi_jp.validate_select(&semi_exists_q).unwrap();

        let (ex_sql, ex_vals) = semi_exists_q.build(PostgresQueryBuilder);
        let ex_stmt = Statement::from_sql_and_values(DbBackend::Postgres, ex_sql, ex_vals);
        let ex_rows = db.query_all_raw(ex_stmt.clone()).await.unwrap();
        assert_eq!(ex_rows.len(), 1, "SEMI EXISTS join should match only Acme item");

        // 3. ANTI join via NOT EXISTS (SELECT ...)
        let mut sub_anti = Query::select();
        sub_anti
            .expr(Expr::val(1))
            .from(Alias::new(brands_tbl))
            .and_where(
                Expr::col((Alias::new(brands_tbl), Alias::new("id")))
                    .equals((Alias::new(items_tbl), Alias::new("brand_id"))),
            )
            .and_where(
                Expr::col((Alias::new(brands_tbl), Alias::new("name"))).pdb_match_any("acme"),
            );

        let mut anti_q = Query::select();
        anti_q
            .column((Alias::new(items_tbl), Alias::new("id")))
            .column((Alias::new(items_tbl), Alias::new("description")))
            .from(Alias::new(items_tbl))
            .and_where(
                Expr::col((Alias::new(items_tbl), Alias::new("description")))
                    .pdb_match_any("running"),
            )
            .and_where(join::anti_not_exists(sub_anti))
            .order_by((Alias::new(items_tbl), Alias::new("id")), Order::Asc)
            .limit(5);

        let anti_jp = JoinPushdown::new()
            .table(items_tbl)
            .table(brands_tbl)
            .join_type(JoinType::Anti)
            .join_key(items_tbl, "brand_id", brands_tbl, "id")
            .limit(5);
        anti_jp.validate_select(&anti_q).unwrap();

        let (anti_sql, anti_vals) = anti_q.build(PostgresQueryBuilder);
        let anti_rows = db
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Postgres,
                anti_sql,
                anti_vals,
            ))
            .await
            .unwrap();
        assert_eq!(anti_rows.len(), 1, "ANTI NOT EXISTS join should exclude Acme item");
        let anti_desc: String = anti_rows[0].try_get("", "description").unwrap();
        assert_eq!(anti_desc, "Ergonomic running keyboard");
    })
    .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB >= 0.28.4 instance via PARADEDB_TEST_URL"]
async fn live_v030_json_dynamic_and_planner_warnings() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::json::{JsonDynamicRules, JsonDynamicType};
    use sea_orm_paradedb::session::{
        pg_search_version_probe, probe_vector_type_capability, set_planner_warnings_error,
    };

    let db = Database::connect(ConnectOptions::new(test_url()))
        .await
        .expect("connect to ParadeDB");

    let caps = pg_search_version_probe(&db)
        .await
        .expect("probe pg_search version");
    assert!(
        caps.json_dynamic,
        "expected pg_search >= 0.28.4 for json_dynamic, got {}",
        caps.version
    );

    set_planner_warnings_error(&db)
        .await
        .expect("set paradedb.planner_warnings = error");

    let _ = db
        .execute_unprepared("DROP TABLE IF EXISTS live_v030_json_docs")
        .await;
    db.execute_unprepared(
        "CREATE TABLE live_v030_json_docs (id INT PRIMARY KEY, attrs JSONB NOT NULL)",
    )
    .await
    .expect("create table");
    db.execute_unprepared(
        r#"INSERT INTO live_v030_json_docs (id, attrs) VALUES (1, '{"brand":"acme","price":42}')"#,
    )
    .await
    .expect("insert initial row");

    let rules = JsonDynamicRules::new()
        .match_key("brand", JsonDynamicType::literal())
        .fallback_tokenizer(Tokenizer::simple(SimpleOptions::default()));
    let idx = ParadeDbIndex::create("idx_live_v030_json_docs")
        .on(Alias::new("live_v030_json_docs"))
        .key("id")
        .field(ParadeDbField::json_dynamic("attrs", rules))
        .build_sql()
        .expect("valid json_dynamic index");
    db.execute_unprepared(&idx)
        .await
        .expect("create json_dynamic index");

    db.execute_unprepared(
        r#"INSERT INTO live_v030_json_docs (id, attrs) VALUES (2, '{"brand":"acme","new_tag":"trail"}')"#,
    )
    .await
    .expect("insert new key row");

    let rows = db
        .query_all_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT id FROM live_v030_json_docs WHERE attrs @@@ 'new_tag:trail' ORDER BY id",
        ))
        .await
        .expect("query dynamically added JSON key");
    assert_eq!(rows.len(), 1);

    let _ = probe_vector_type_capability(&db, "halfvec", "SELECT 1").await;

    let _ = db
        .execute_unprepared("DROP TABLE IF EXISTS live_v030_json_docs")
        .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB >= 0.28.4 instance via PARADEDB_TEST_URL"]
async fn live_v030_pdb_vector_exact_search_recall_and_chunked() {
    use sea_orm::DbBackend;
    use sea_orm_paradedb::chunk::nearest_documents;
    use sea_orm_paradedb::diagnostics::explain;
    use sea_orm_paradedb::session::{measure_recall_at_k, vector_exact_search};
    use sea_orm_paradedb::types::PdbVector;

    let db = Database::connect(ConnectOptions::new(test_url()))
        .await
        .expect("connect to ParadeDB");

    let _ = db
        .execute_unprepared("DROP TABLE IF EXISTS live_v030_chunks")
        .await;
    db.execute_unprepared(
        "CREATE TABLE live_v030_chunks (id INT PRIMARY KEY, document_id BIGINT NOT NULL, embedding pdb.vector(3))",
    )
    .await
    .expect("create chunks table");
    let v1 = PdbVector::new(vec![1.0, 0.0, 0.0]).unwrap();
    let v2 = PdbVector::new(vec![0.0, 1.0, 0.0]).unwrap();
    db.execute_unprepared(&format!(
        "INSERT INTO live_v030_chunks (id, document_id, embedding) VALUES (1, 10, '{}'::pdb.vector(3)), (2, 10, '{}'::pdb.vector(3)), (3, 20, '{}'::pdb.vector(3))",
        v1,
        v2,
        v2,
    ))
    .await
    .expect("insert chunks");

    let idx = ParadeDbIndex::create("idx_live_v030_chunks")
        .on(Alias::new("live_v030_chunks"))
        .key("id")
        .field(ParadeDbField::col("document_id"))
        .vector(VectorField::col("embedding", VectorMetric::Cosine))
        .build_sql()
        .unwrap();
    db.execute_unprepared(&idx)
        .await
        .expect("create chunk index");

    let q = nearest_documents(
        "live_v030_chunks",
        "document_id",
        "embedding",
        VectorMetric::Cosine,
        vec![1.0_f32, 0.0, 0.0],
        2,
    )
    .unwrap();
    let (sql, vals) = q.build(PostgresQueryBuilder);
    let stmt = Statement::from_sql_and_values(DbBackend::Postgres, sql.clone(), vals.clone());
    let plan = explain(&db, stmt).await.expect("explain chunked search");
    plan.assert_distinct_by("document_id")
        .expect("expected distinct_by=document_id in EXPLAIN");

    let exact_rows = vector_exact_search(&db, sql.clone(), vals.0.clone())
        .await
        .expect("exact search");
    assert!(!exact_rows.is_empty());

    let recall = measure_recall_at_k(&db, &[(sql, vals.0)], "document_id", 2, Some(8))
        .await
        .expect("measure recall@k");
    assert!((0.0..=1.0).contains(&recall));

    let _ = db
        .execute_unprepared("DROP TABLE IF EXISTS live_v030_chunks")
        .await;
}

#[tokio::test]
#[ignore = "requires live ParadeDB >= 0.28.4 instance via PARADEDB_TEST_URL"]
async fn live_v030_citus_capability_check() {
    use sea_orm::DbBackend;

    let db = Database::connect(ConnectOptions::new(test_url()))
        .await
        .expect("connect to ParadeDB");

    let row = db
        .query_one_raw(Statement::from_string(
            DbBackend::Postgres,
            "SELECT 1 AS present FROM pg_extension WHERE extname = 'citus'",
        ))
        .await
        .expect("query pg_extension");
    if row.is_none() {
        eprintln!(
            "SKIPPING live_v030_citus_capability_check: citus extension is not installed on target server"
        );
    }
}

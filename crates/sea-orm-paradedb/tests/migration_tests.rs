#![cfg(feature = "migration")]

use sea_orm::{DbBackend, DbErr, MockDatabase, MockExecResult};
use sea_orm_migration::prelude::*;
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex, VectorField, VectorMetric};
use sea_orm_paradedb::migration::{
    ParadeDbSchemaManagerExt, create_index_concurrently, drop_index_concurrently,
    reindex_concurrently,
};
use sea_orm_paradedb::synonym::{
    SynonymIndexCreateStatement, SynonymTableCreateStatement, SynonymTableDropStatement,
};
use sea_orm_paradedb::tokenizer::{LiteralOptions, SimpleOptions, Tokenizer, UnicodeWordsOptions};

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

fn ok_exec() -> MockExecResult {
    MockExecResult {
        last_insert_id: 0,
        rows_affected: 0,
    }
}

struct ConcurrentRebuildMigration;

impl MigrationName for ConcurrentRebuildMigration {
    fn name(&self) -> &str {
        "m20261221_000001_concurrent_paradedb_rebuild"
    }
}

#[async_trait::async_trait]
impl MigrationTrait for ConcurrentRebuildMigration {
    fn use_transaction(&self) -> Option<bool> {
        Some(false)
    }

    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        let idx_v2 = ParadeDbIndex::create("search_idx_v2")
            .on(MockItems::Table)
            .if_not_exists()
            .key(MockItems::Id)
            .field(ParadeDbField::col(MockItems::Description));
        manager.create_paradedb_index_concurrently(idx_v2).await
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .drop_paradedb_index_concurrently("search_idx_v2", true)
            .await
    }
}

#[tokio::test]
async fn schema_manager_executes_extension_index_alter_reindex_and_synonyms() {
    let db = MockDatabase::new(DbBackend::Postgres)
        .append_exec_results([
            ok_exec(),
            ok_exec(),
            ok_exec(),
            ok_exec(),
            ok_exec(),
            ok_exec(),
            ok_exec(),
            ok_exec(),
        ])
        .into_connection();

    let manager = SchemaManager::new(&db);

    manager.create_pg_search_extension().await.unwrap();

    let idx =
        ParadeDbIndex::create("search_idx")
            .on(MockItems::Table)
            .if_not_exists()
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
            .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
            .target_segment_count(16);

    manager.create_paradedb_index(idx).await.unwrap();
    manager
        .alter_paradedb_index(ParadeDbIndex::alter("search_idx").replication(1))
        .await
        .unwrap();
    manager.reindex_paradedb_index("search_idx").await.unwrap();
    manager
        .drop_paradedb_index("search_idx", true)
        .await
        .unwrap();
    manager
        .create_synonym_table(
            SynonymTableCreateStatement::new(Alias::new("shop_synonyms")).if_not_exists(),
        )
        .await
        .unwrap();
    manager
        .create_synonym_index(
            SynonymIndexCreateStatement::new("shop_synonyms_idx", Alias::new("shop_synonyms"))
                .with_tokenizer(Tokenizer::simple(
                    SimpleOptions::default().stemmer("english"),
                )),
        )
        .await
        .unwrap();
    manager
        .drop_synonym_table(SynonymTableDropStatement::new(Alias::new("shop_synonyms")).if_exists())
        .await
        .unwrap();

    let log = db.into_transaction_log();
    let sqls: Vec<String> = log
        .iter()
        .flat_map(|t| t.statements().iter().map(|s| s.sql.clone()))
        .collect();

    assert_eq!(sqls.len(), 8);
    assert_eq!(sqls[0], "CREATE EXTENSION IF NOT EXISTS pg_search");
    assert!(
        sqls[1].starts_with(
            r#"CREATE INDEX IF NOT EXISTS "search_idx" ON "mock_items" USING paradedb"#
        )
    );
    assert_eq!(sqls[2], r#"ALTER INDEX "search_idx" SET (replication = 1)"#);
    assert_eq!(sqls[3], r#"REINDEX INDEX "search_idx""#);
    assert_eq!(sqls[4], r#"DROP INDEX IF EXISTS "search_idx""#);
    assert_eq!(
        sqls[5],
        r#"CREATE TABLE IF NOT EXISTS "shop_synonyms" ("id" SERIAL PRIMARY KEY, "rule" pdb.synonym_rule NOT NULL)"#
    );
    assert_eq!(
        sqls[6],
        r#"CREATE INDEX "shop_synonyms_idx" ON "shop_synonyms" USING paradedb (("rule"::pdb.simple('stemmer=english')))"#
    );
    assert_eq!(sqls[7], r#"DROP TABLE IF EXISTS "shop_synonyms""#);
}

#[tokio::test]
async fn scalar_partition_sets_and_resets_vector_guc() {
    let db = MockDatabase::new(DbBackend::Postgres)
        .append_exec_results([ok_exec(), ok_exec(), ok_exec()])
        .into_connection();
    let manager = SchemaManager::new(&db);

    let idx = ParadeDbIndex::create("tenant_vec_idx")
        .on(MockItems::Table)
        .key(MockItems::Id)
        .field(ParadeDbField::col(MockItems::Description))
        .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
        .partition_by([MockItems::Rating])
        .allow_scalar_partition();
    manager.create_paradedb_index(idx).await.unwrap();

    let log = db.into_transaction_log();
    let sqls: Vec<String> = log
        .iter()
        .flat_map(|t| t.statements().iter().map(|s| s.sql.clone()))
        .collect();
    assert_eq!(sqls.len(), 3);
    assert_eq!(sqls[0], "SET paradedb.vector_allow_scalar_partition = on");
    assert!(sqls[1].contains("partition_by = 'rating'"));
    assert_eq!(sqls[2], "RESET paradedb.vector_allow_scalar_partition");
}

#[tokio::test]
async fn scalar_partition_resets_vector_guc_when_create_fails() {
    let db = MockDatabase::new(DbBackend::Postgres)
        .append_exec_results([ok_exec()])
        .append_exec_errors([DbErr::Custom("create failed".into())])
        .append_exec_results([ok_exec()])
        .into_connection();
    let manager = SchemaManager::new(&db);

    let idx = ParadeDbIndex::create("tenant_vec_idx")
        .on(MockItems::Table)
        .key(MockItems::Id)
        .field(ParadeDbField::col(MockItems::Description))
        .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
        .partition_by([MockItems::Rating])
        .allow_scalar_partition();
    let err = manager.create_paradedb_index(idx).await.unwrap_err();
    assert!(err.to_string().contains("create failed"));

    let log = db.into_transaction_log();
    let sqls: Vec<String> = log
        .iter()
        .flat_map(|t| t.statements().iter().map(|s| s.sql.clone()))
        .collect();
    assert_eq!(sqls[0], "SET paradedb.vector_allow_scalar_partition = on");
    assert!(sqls[1].contains("CREATE INDEX"));
    assert_eq!(sqls[2], "RESET paradedb.vector_allow_scalar_partition");
}

#[tokio::test]
async fn concurrent_migration_works_outside_tx_and_rejects_inside_tx() {
    let db = MockDatabase::new(DbBackend::Postgres)
        .append_exec_results([ok_exec(), ok_exec()])
        .into_connection();

    let migration = ConcurrentRebuildMigration;
    assert_eq!(migration.use_transaction(), Some(false));

    // Outside transaction -> succeeds
    let manager = SchemaManager::new(&db);
    migration.up(&manager).await.unwrap();
    migration.down(&manager).await.unwrap();

    // Inside transaction -> refused before touching the database
    let tx_manager = manager.begin().await.unwrap();
    let err = migration.up(&tx_manager).await.unwrap_err();
    assert!(
        err.to_string().contains("use_transaction"),
        "expected ConcurrentInTransaction message, got: {err}"
    );

    let err_drop = tx_manager
        .drop_paradedb_index_concurrently("search_idx_v2", true)
        .await
        .unwrap_err();
    assert!(err_drop.to_string().contains("CONCURRENTLY"));

    let err_reindex = tx_manager
        .reindex_paradedb_index_concurrently("search_idx_v2")
        .await
        .unwrap_err();
    assert!(err_reindex.to_string().contains("CONCURRENTLY"));

    let err_syn = tx_manager
        .create_synonym_index_concurrently(SynonymIndexCreateStatement::new(
            "syn_idx",
            Alias::new("shop_synonyms"),
        ))
        .await
        .unwrap_err();
    assert!(err_syn.to_string().contains("CONCURRENTLY"));
}

#[tokio::test]
async fn standalone_concurrent_helpers_and_non_postgres_guard() {
    let pg = MockDatabase::new(DbBackend::Postgres)
        .append_exec_results([ok_exec(), ok_exec(), ok_exec()])
        .into_connection();

    let idx = ParadeDbIndex::create("standalone_idx")
        .on(MockItems::Table)
        .key(MockItems::Id)
        .field(ParadeDbField::col(MockItems::Description));
    create_index_concurrently(&pg, idx).await.unwrap();
    reindex_concurrently(&pg, "standalone_idx").await.unwrap();
    drop_index_concurrently(&pg, "standalone_idx", true)
        .await
        .unwrap();

    let sqlite = MockDatabase::new(DbBackend::Sqlite).into_connection();
    let sqlite_mgr = SchemaManager::new(&sqlite);
    let err = sqlite_mgr.create_pg_search_extension().await.unwrap_err();
    assert!(err.to_string().contains("PostgreSQL"));
}

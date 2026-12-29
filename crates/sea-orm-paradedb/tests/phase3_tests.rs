use std::collections::BTreeMap;

use insta::assert_snapshot;
use sea_orm::entity::prelude::*;
use sea_orm::{
    DatabaseBackend, DbBackend, FromQueryResult, MockDatabase, QueryFilter, QuerySelect,
    QueryTrait, Value,
};
use sea_orm_paradedb::diagnostics::{
    self, ExplainOptions, VerifyAllIndexesOptions, VerifyIndexOptions,
};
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
        pub rating: i32,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[test]
fn select_ext_score_snippets_and_limit() {
    let stmt = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .column(mock_items::Column::Description)
        .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
        .pdb_select_score(
            mock_items::Column::Id,
            "score",
            sea_orm_paradedb::search::ScoreVisibility::PrivateIndex,
        )
        .unwrap()
        .pdb_select_explain_score(mock_items::Column::Id, "score_detail")
        .unwrap()
        .pdb_snippet_as(
            mock_items::Column::Description,
            "snippet",
            SnippetOptions::default()
                .start_tag("<mark>")
                .end_tag("</mark>")
                .max_num_chars(100),
        )
        .unwrap()
        .pdb_snippets_as(
            mock_items::Column::Description,
            "snippets",
            SnippetsOptions::default()
                .limit(3)
                .offset(0)
                .sort_by(SnippetSortBy::Position),
        )
        .unwrap()
        .pdb_snippet_positions_as(
            mock_items::Column::Description,
            "positions",
            SnippetPositionsOptions::default().limit(2).offset(0),
        )
        .unwrap()
        .pdb_order_by_score_desc_with_tiebreak(mock_items::Column::Id, mock_items::Column::Id, 10)
        .unwrap()
        .limit(10)
        .pdb_require_limit()
        .unwrap()
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", pdb.score("mock_items"."id") AS "score", pdb.explain_score("mock_items"."id") AS "score_detail", pdb.snippet("mock_items"."description", start_tag => $1, end_tag => $2, max_num_chars => 100) AS "snippet", pdb.snippets("mock_items"."description", "limit" => 3, "offset" => 0, sort_by => 'position') AS "snippets", pdb.snippet_positions("mock_items"."description", "limit" => 2, "offset" => 0) AS "positions" FROM "mock_items" WHERE "mock_items"."description" ||| $3 ORDER BY pdb.score("mock_items"."id") DESC, "mock_items"."id" ASC LIMIT $4"#,
    );
}

#[test]
fn select_ext_pdb_all_and_order_by_score() {
    let stmt = mock_items::Entity::find()
        .pdb_all(mock_items::Column::Id)
        .pdb_order_by_score_desc(mock_items::Column::Id)
        .unwrap()
        .limit(20)
        .pdb_require_limit()
        .unwrap()
        .build(DbBackend::Postgres);

    assert_snapshot!(
        stmt.sql,
        @r#"SELECT "mock_items"."id", "mock_items"."description", "mock_items"."rating" FROM "mock_items" WHERE "mock_items"."id" @@@ pdb.all() ORDER BY pdb.score("mock_items"."id") DESC LIMIT $1"#,
    );
}

#[test]
fn select_ext_rejects_fuzzy_highlighting_missing_predicate_and_missing_limit() {
    // Fuzzy cast rejected on pdb_snippet
    let err = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any(search::fuzzy("shose", 2).unwrap()))
        .pdb_snippet(mock_items::Column::Description, SnippetOptions::default())
        .unwrap_err();
    assert_eq!(err, ValidationError::FuzzyHighlightingUnsupported);

    // Fuzzy added AFTER snippet still rejected by pdb_require_limit
    let err = mock_items::Entity::find()
        .pdb_all(mock_items::Column::Id)
        .pdb_snippet(mock_items::Column::Description, SnippetOptions::default())
        .unwrap()
        .filter(mock_items::Column::Description.pdb_match_any(search::fuzzy("shose", 1).unwrap()))
        .limit(5)
        .pdb_require_limit()
        .unwrap_err();
    assert_eq!(err, ValidationError::FuzzyHighlightingUnsupported);

    // Missing predicate rejected on pdb_select_score, score order, and pdb_snippet
    let err = mock_items::Entity::find()
        .pdb_select_score(
            mock_items::Column::Id,
            "score",
            sea_orm_paradedb::search::ScoreVisibility::PrivateIndex,
        )
        .unwrap_err();
    assert!(matches!(
        err,
        ValidationError::MissingParadeDbPredicate { .. }
    ));

    let err = mock_items::Entity::find()
        .pdb_order_by_score_desc(mock_items::Column::Id)
        .unwrap_err();
    assert!(matches!(
        err,
        ValidationError::MissingParadeDbPredicate { .. }
    ));

    let err = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_select_score(
            mock_items::Column::Id,
            "score-col",
            sea_orm_paradedb::search::ScoreVisibility::PrivateIndex,
        )
        .unwrap_err();
    assert!(matches!(err, ValidationError::InvalidAlias(_)));

    let err = mock_items::Entity::find()
        .filter(
            mock_items::Column::Description
                .pdb_search(search::parse("shose~2", Default::default()).unwrap()),
        )
        .pdb_snippet(mock_items::Column::Description, SnippetOptions::default())
        .unwrap_err();
    assert_eq!(err, ValidationError::FuzzyHighlightingUnsupported);

    let err = mock_items::Entity::find()
        .pdb_snippet(mock_items::Column::Description, SnippetOptions::default())
        .unwrap_err();
    assert!(matches!(
        err,
        ValidationError::MissingParadeDbPredicate { .. }
    ));

    // Missing LIMIT rejected on pdb_require_limit
    let err = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_snippet(mock_items::Column::Description, SnippetOptions::default())
        .unwrap()
        .pdb_require_limit()
        .unwrap_err();
    assert!(matches!(
        err,
        ValidationError::MissingLimit {
            context: "snippets"
        }
    ));

    let err = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_snippet(mock_items::Column::Description, SnippetOptions::default())
        .unwrap()
        .pdb_checked()
        .unwrap_err();
    assert!(matches!(
        err,
        ValidationError::MissingLimit {
            context: "snippets"
        }
    ));

    // Non-fuzzy parse plus a '~' in an unrelated bind remains highlightable
    mock_items::Entity::find()
        .filter(
            mock_items::Column::Description
                .pdb_search(search::parse("shoes", Default::default()).unwrap()),
        )
        .pdb_snippet_as(
            mock_items::Column::Description,
            "snippet",
            SnippetOptions::default().start_tag("<mark>~"),
        )
        .unwrap()
        .limit(5)
        .pdb_require_limit()
        .unwrap();
}

#[derive(Debug, FromQueryResult)]
struct ScoreRow {
    id: i32,
    score: f32,
}

#[tokio::test]
async fn checked_fetch_enforces_limit_and_loads_rows() {
    let err = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_select_score(
            mock_items::Column::Id,
            "score",
            sea_orm_paradedb::search::ScoreVisibility::PrivateIndex,
        )
        .unwrap()
        .pdb_all_checked(&MockDatabase::new(DatabaseBackend::Postgres).into_connection())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        sea_orm_paradedb::ParadeDbError::Validation(ValidationError::MissingLimit { .. })
    ));

    let db = MockDatabase::new(DatabaseBackend::Postgres)
        .append_query_results([[row(vec![
            ("id", Value::from(1_i32)),
            ("score", Value::from(1.5_f32)),
        ])]])
        .into_connection();
    let hits = mock_items::Entity::find()
        .select_only()
        .column(mock_items::Column::Id)
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_select_score(
            mock_items::Column::Id,
            "score",
            sea_orm_paradedb::search::ScoreVisibility::PrivateIndex,
        )
        .unwrap()
        .pdb_order_by_score_desc_with_tiebreak(mock_items::Column::Id, mock_items::Column::Id, 10)
        .unwrap()
        .pdb_limit(5)
        .unwrap()
        .pdb_checked()
        .unwrap()
        .into_model::<_, ScoreRow>(&db)
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, 1);
    assert_eq!(hits[0].score, 1.5);
}

fn row(pairs: Vec<(&str, Value)>) -> BTreeMap<String, Value> {
    pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
}

#[tokio::test]
async fn diagnostics_async_helpers_with_mock_postgres() {
    let db = MockDatabase::new(DatabaseBackend::Postgres)
        .append_query_results([
            // 1. version_info
            vec![row(vec![
                ("version", Value::from("0.28.3")),
                ("build_mode", Value::from("release")),
            ])],
            // 2. indexes
            vec![row(vec![
                ("schemaname", Value::from("public")),
                ("tablename", Value::from("mock_items")),
                ("indexname", Value::from("search_idx")),
                ("indexrelid", Value::from(16384_i64)),
                ("num_segments", Value::from(2_i32)),
                ("total_docs", Value::from(42_i64)),
            ])],
            // 3. index_segments
            vec![row(vec![
                ("partition_name", Value::from("default")),
                ("segment_idx", Value::from(0_i32)),
                ("segment_id", Value::from("seg-uuid-0")),
                ("num_docs", Value::from(42_i64)),
                ("num_deleted", Value::from(1_i64)),
                ("max_doc", Value::from(43_i64)),
            ])],
            // 4. verify_index
            vec![row(vec![
                ("check_name", Value::from("segment_integrity")),
                ("passed", Value::from(true)),
                ("details", Value::String(None)),
            ])],
            // 5. verify_all_indexes
            vec![row(vec![
                ("schemaname", Value::from("public")),
                ("indexname", Value::from("search_idx")),
                ("check_name", Value::from("segment_integrity")),
                ("passed", Value::from(true)),
                ("details", Value::from("ok")),
            ])],
            // 6. synonym_expansion
            vec![row(vec![
                ("position", Value::from(0_i32)),
                ("token", Value::from("sofa")),
                (
                    "alternatives",
                    Value::from(vec!["couch".to_owned(), "sofa".to_owned()]),
                ),
            ])],
            // 7. vector_config
            vec![row(vec![
                ("index_oid", Value::from(16384_i64)),
                ("quantized", Value::from(true)),
                ("layers", Value::from(vec![8_i32, 32_i32])),
                ("bytes_per_row", Value::from(64_i32)),
                ("settings_version", Value::from(1_i32)),
            ])],
            // 8. storage_info
            vec![row(vec![
                ("block", Value::from(0_i64)),
                ("max_offset", Value::from(12_i32)),
            ])],
            // 9. find_ctid
            vec![row(vec![(
                "find_ctid",
                Value::from(vec!["seg-uuid-0".to_owned()]),
            )])],
            // 10. merge_lock_garbage_collect
            vec![row(vec![("pid", Value::from(9912_i32))])],
            // 11. index_created_at
            vec![row(vec![(
                "created_at",
                Value::from("2026-12-23 10:00:00+00"),
            )])],
            // 12. index_created_by
            vec![row(vec![("created_by", Value::from("0.28.3"))])],
            // 13. index_fields
            vec![row(vec![(
                "fields",
                Value::Json(Some(Box::new(serde_json::json!({"id": "i64"})))),
            )])],
            // 14. layer_sizes
            vec![row(vec![(
                "sizes",
                Value::Json(Some(Box::new(serde_json::json!([1000.0, 10000.0])))),
            )])],
            // 15. vector_dims
            vec![row(vec![("dims", Value::from(3_i32))])],
            // 16. schema
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(serde_json::json!({"name": "description"})))),
            )])],
            // 17. index_info
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(serde_json::json!({"segment_idx": 0})))),
            )])],
            // 18. merge_info
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(serde_json::json!({"merge_pid": 12})))),
            )])],
            // 19. vacuum_info
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(
                    serde_json::json!({"segment_id": "seg-uuid-0"}),
                ))),
            )])],
            // 20. page_info
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(serde_json::json!({"block": 0})))),
            )])],
            // 21. vector_info
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(serde_json::json!({"segment_idx": 0})))),
            )])],
            // 22. vector_clusters
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(serde_json::json!({"cluster": 1})))),
            )])],
            // 23. vector_estimator_info
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(serde_json::json!({"error": 0.01})))),
            )])],
            // 24. background_layer_sizes
            vec![row(vec![(
                "sizes",
                Value::Json(Some(Box::new(serde_json::json!([2000.0])))),
            )])],
            // 25. combined_layer_sizes
            vec![row(vec![(
                "sizes",
                Value::Json(Some(Box::new(serde_json::json!([1000.0, 2000.0])))),
            )])],
            // 26. index_layer_info
            vec![row(vec![(
                "row",
                Value::Json(Some(Box::new(serde_json::json!({"layer": "foreground"})))),
            )])],
            // 27. explain
            vec![
                row(vec![(
                    "QUERY PLAN",
                    Value::from("Limit  (cost=0.00..1.00 rows=5 width=36)"),
                )]),
                row(vec![(
                    "QUERY PLAN",
                    Value::from("  ->  Custom Scan (ParadeDB Base Scan) on mock_items"),
                )]),
                row(vec![("QUERY PLAN", Value::from("        Scores: true"))]),
                row(vec![(
                    "QUERY PLAN",
                    Value::from("        Exec Method: TopKScanExecState"),
                )]),
            ],
        ])
        .into_connection();

    let ver = diagnostics::version_info(&db).await.unwrap();
    assert_eq!(ver.version, "0.28.3");
    assert_eq!(ver.build_mode, "release");

    let idxs = diagnostics::indexes(&db).await.unwrap();
    assert_eq!(idxs.len(), 1);
    assert_eq!(idxs[0].indexname, "search_idx");
    assert_eq!(idxs[0].total_docs, 42);

    let segs = diagnostics::index_segments(&db, "search_idx")
        .await
        .unwrap();
    assert_eq!(segs.len(), 1);
    assert_eq!(segs[0].num_docs, 42);

    let v1 = diagnostics::verify_index(
        &db,
        "search_idx",
        VerifyIndexOptions::default().heapallindexed(true),
    )
    .await
    .unwrap();
    assert!(v1[0].passed);

    let v_all = diagnostics::verify_all_indexes(&db, VerifyAllIndexesOptions::default())
        .await
        .unwrap();
    assert_eq!(v_all[0].indexname, "search_idx");

    let syn = diagnostics::synonym_expansion(&db, "shop_syn_idx", "sofa")
        .await
        .unwrap();
    assert_eq!(syn[0].alternatives, vec!["couch", "sofa"]);

    let vcfg = diagnostics::vector_config(&db, "search_idx", "embedding")
        .await
        .unwrap();
    assert!(vcfg[0].quantized);
    assert_eq!(vcfg[0].layers, Some(vec![8, 32]));
    assert_eq!(vcfg[0].bytes_per_row, Some(64));
    assert_eq!(vcfg[0].settings_version, Some(1));

    let sinfo = diagnostics::storage_info(&db, "search_idx").await.unwrap();
    assert_eq!(sinfo[0].max_offset, 12);

    let ctids = diagnostics::find_ctid(&db, "search_idx", "(0,1)")
        .await
        .unwrap();
    assert_eq!(ctids, vec!["seg-uuid-0"]);

    let pids = diagnostics::merge_lock_garbage_collect(&db, "search_idx")
        .await
        .unwrap();
    assert_eq!(pids, vec![9912]);

    let created_at = diagnostics::index_created_at(&db, "search_idx")
        .await
        .unwrap();
    assert!(created_at.is_some());

    let created_by = diagnostics::index_created_by(&db, "search_idx")
        .await
        .unwrap();
    assert_eq!(created_by.as_deref(), Some("0.28.3"));

    let fields = diagnostics::index_fields(&db, "search_idx").await.unwrap();
    assert_eq!(fields["id"], "i64");

    let layers = diagnostics::layer_sizes(&db, "search_idx").await.unwrap();
    assert_eq!(layers, vec![1000.0, 10000.0]);

    let dims = diagnostics::vector_dims(&db, "[1,2,3]").await.unwrap();
    assert_eq!(dims, 3);

    let schema_rows = diagnostics::schema(&db, "search_idx").await.unwrap();
    assert_eq!(schema_rows[0]["name"], "description");
    let info = diagnostics::index_info(&db, "search_idx", Some(false))
        .await
        .unwrap();
    assert_eq!(info[0]["segment_idx"], 0);
    let merges = diagnostics::merge_info(&db, "search_idx").await.unwrap();
    assert_eq!(merges[0]["merge_pid"], 12);
    let vacuums = diagnostics::vacuum_info(&db, "search_idx").await.unwrap();
    assert_eq!(vacuums[0]["segment_id"], "seg-uuid-0");
    let pages = diagnostics::page_info(&db, "search_idx", 0).await.unwrap();
    assert_eq!(pages[0]["block"], 0);
    let vectors = diagnostics::vector_info(&db, "search_idx", "embedding")
        .await
        .unwrap();
    assert_eq!(vectors[0]["segment_idx"], 0);
    let clusters = diagnostics::vector_clusters(&db, "search_idx", "embedding")
        .await
        .unwrap();
    assert_eq!(clusters[0]["cluster"], 1);
    let estimator = diagnostics::vector_estimator_info(&db, "search_idx", "embedding", None)
        .await
        .unwrap();
    assert_eq!(estimator[0]["error"], 0.01);
    let background = diagnostics::background_layer_sizes(&db, "search_idx")
        .await
        .unwrap();
    assert_eq!(background, vec![2000.0]);
    let combined = diagnostics::combined_layer_sizes(&db, "search_idx")
        .await
        .unwrap();
    assert_eq!(combined, vec![1000.0, 2000.0]);
    let layers = diagnostics::index_layer_info(&db).await.unwrap();
    assert_eq!(layers[0]["layer"], "foreground");

    let stmt = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_order_by_score_desc(mock_items::Column::Id)
        .unwrap()
        .limit(5)
        .build(DbBackend::Postgres);
    let plan = diagnostics::explain_with(&db, stmt, ExplainOptions::default().costs(true))
        .await
        .unwrap();
    assert!(plan.uses_paradedb_scan());
    assert!(plan.uses_top_k());
    assert!(plan.scores_enabled());
    assert!(plan.text().contains("Custom Scan (ParadeDB Base Scan)"));
}

#[tokio::test]
async fn diagnostics_reject_non_postgres_backend() {
    let db = MockDatabase::new(DatabaseBackend::Sqlite).into_connection();
    let err = diagnostics::version_info(&db).await.unwrap_err();
    assert!(err.to_string().contains("DbBackend::Postgres"));
}

#[tokio::test]
async fn vector_config_decodes_null_quantization_fields() {
    let db = MockDatabase::new(DatabaseBackend::Postgres)
        .append_query_results([vec![row(vec![
            ("index_oid", Value::from(16384_i64)),
            ("quantized", Value::from(false)),
            ("layers", Value::from(None::<Vec<i32>>)),
            ("bytes_per_row", Value::Int(None)),
            ("settings_version", Value::Int(None)),
        ])]])
        .into_connection();

    let config = diagnostics::vector_config(&db, "search_idx", "embedding")
        .await
        .unwrap();
    assert_eq!(config.len(), 1);
    assert!(!config[0].quantized);
    assert_eq!(config[0].layers, None);
    assert_eq!(config[0].bytes_per_row, None);
    assert_eq!(config[0].settings_version, None);
}

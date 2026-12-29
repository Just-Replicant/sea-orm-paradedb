#![cfg(feature = "sea-query-1")]

use insta::assert_snapshot;
use sea_query::{Expr, ExprTrait, Iden, PostgresQueryBuilder, Query, Value};
use sea_query_paradedb::ValidationError;
use sea_query_paradedb::diagnostics::{
    self, ExplainFormat, ExplainOptions, FN_INDEX_CREATED_AT, FN_INDEX_SEGMENTS, FN_INDEXES,
    FN_SYNONYM_EXPANSION, FN_VECTOR_CONFIG, FN_VECTOR_ESTIMATOR_INFO, FN_VECTOR_INFO,
    FN_VERIFY_ALL_INDEXES, FN_VERIFY_INDEX, VerifyAllIndexesOptions, VerifyIndexOptions,
};
use sea_query_paradedb::expr::ParadeDbExpr;
use sea_query_paradedb::search::{
    self, FN_EXPLAIN_SCORE, FN_SCORE, FN_SNIPPET, FN_SNIPPET_POSITIONS, FN_SNIPPETS,
    FuzzyTermOptions, MatchOptions, SnippetOptions, SnippetPositionsOptions, SnippetSortBy,
    SnippetsOptions, select_has_fuzzy, select_has_limit, select_has_paradedb_predicate,
    select_has_score, select_has_snippet, validate_select_for_snippet, validate_select_limit,
};
use std::collections::BTreeMap;

#[derive(Iden)]
enum MockItems {
    Table,
    Id,
    Description,
    Embedding,
}

#[test]
fn score_and_explain_score_sql() {
    let (sql, vals) = Query::select()
        .column(MockItems::Id)
        .expr_as(search::score(MockItems::Id), "score")
        .expr_as(search::explain_score(MockItems::Id), "score_explanation")
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_match_any("running shoes"))
        .order_by_expr(search::score(MockItems::Id), sea_query::Order::Desc)
        .order_by(MockItems::Id, sea_query::Order::Asc)
        .limit(10)
        .build(PostgresQueryBuilder);

    assert_snapshot!(
        sql,
        @r#"SELECT "id", pdb.score("id") AS "score", pdb.explain_score("id") AS "score_explanation" FROM "mock_items" WHERE "description" ||| $1 ORDER BY pdb.score("id") DESC, "id" ASC LIMIT $2"#,
    );
    assert_eq!(
        vals.0,
        vec![Value::from("running shoes"), Value::from(10_u64)]
    );
}

#[test]
fn snippet_snippets_and_snippet_positions_sql() {
    let snip_default = search::snippet(MockItems::Description, SnippetOptions::default()).unwrap();
    let snip_full = search::snippet(
        MockItems::Description,
        SnippetOptions::default()
            .start_tag("<mark>")
            .end_tag("</mark>")
            .max_num_chars(120)
            .limit(2)
            .offset(1),
    )
    .unwrap();
    let snips_full = search::snippets(
        MockItems::Description,
        SnippetsOptions::default()
            .start_tag("<em>")
            .end_tag("</em>")
            .max_num_chars(60)
            .limit(3)
            .offset(0)
            .sort_by(SnippetSortBy::Position),
    )
    .unwrap();
    let pos = search::snippet_positions(
        MockItems::Description,
        SnippetPositionsOptions::default().limit(4).offset(2),
    )
    .unwrap();

    let (sql, vals) = Query::select()
        .expr_as(snip_default, "s0")
        .expr_as(snip_full, "s1")
        .expr_as(snips_full, "s2")
        .expr_as(pos, "p")
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_match_any("shoes"))
        .limit(5)
        .build(PostgresQueryBuilder);

    assert_snapshot!(
        sql,
        @r#"SELECT pdb.snippet("description") AS "s0", pdb.snippet("description", start_tag => $1, end_tag => $2, max_num_chars => 120, "limit" => 2, "offset" => 1) AS "s1", pdb.snippets("description", start_tag => $3, end_tag => $4, max_num_chars => 60, "limit" => 3, "offset" => 0, sort_by => 'position') AS "s2", pdb.snippet_positions("description", "limit" => 4, "offset" => 2) AS "p" FROM "mock_items" WHERE "description" ||| $5 LIMIT $6"#,
    );
    assert_eq!(
        vals.0,
        vec![
            Value::from("<mark>"),
            Value::from("</mark>"),
            Value::from("<em>"),
            Value::from("</em>"),
            Value::from("shoes"),
            Value::from(5_u64),
        ]
    );
}

#[test]
fn snippet_options_validation() {
    assert!(matches!(
        search::snippet(
            MockItems::Description,
            SnippetOptions::default().max_num_chars(0)
        ),
        Err(ValidationError::InvalidSnippetOption {
            option: "max_num_chars",
            ..
        })
    ));
    assert!(matches!(
        search::snippet(MockItems::Description, SnippetOptions::default().limit(0)),
        Err(ValidationError::InvalidSnippetOption {
            option: "limit",
            ..
        })
    ));
    assert!(matches!(
        search::snippets(
            MockItems::Description,
            SnippetsOptions::default().max_num_chars(u32::MAX)
        ),
        Err(ValidationError::InvalidSnippetOption {
            option: "max_num_chars",
            ..
        })
    ));
    assert!(matches!(
        search::snippet_positions(
            MockItems::Description,
            SnippetPositionsOptions::default().offset(u32::MAX)
        ),
        Err(ValidationError::InvalidSnippetOption {
            option: "offset",
            ..
        })
    ));
}

#[test]
fn select_validation_rejects_fuzzy_highlighting_and_missing_limit() {
    // Valid query with predicate, snippet, score, and LIMIT
    let mut ok_select = Query::select();
    ok_select
        .column(MockItems::Id)
        .expr_as(search::score(MockItems::Id), "score")
        .expr_as(
            search::snippet(MockItems::Description, SnippetOptions::default()).unwrap(),
            "snippet",
        )
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_match_any("shoes"))
        .limit(10);
    assert!(select_has_paradedb_predicate(&ok_select));
    assert!(select_has_score(&ok_select));
    assert!(select_has_snippet(&ok_select));
    assert!(select_has_limit(&ok_select));
    assert!(!select_has_fuzzy(&ok_select));
    assert!(validate_select_for_snippet(&ok_select).is_ok());
    assert!(validate_select_limit(&ok_select).is_ok());

    // Missing LIMIT fails
    let mut no_limit = Query::select();
    no_limit
        .expr(search::snippet(MockItems::Description, SnippetOptions::default()).unwrap())
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_match_any("shoes"));
    assert!(!select_has_limit(&no_limit));
    assert!(matches!(
        validate_select_limit(&no_limit),
        Err(ValidationError::MissingLimit {
            context: "snippets"
        })
    ));

    // Subquery LIMIT does NOT satisfy outer LIMIT
    let mut sub = Query::select();
    sub.column(MockItems::Id).from(MockItems::Table).limit(5);
    let mut outer_no_limit = Query::select();
    outer_no_limit
        .expr(search::snippet(MockItems::Description, SnippetOptions::default()).unwrap())
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_match_any("shoes"))
        .and_where(Expr::col(MockItems::Id).in_subquery(sub));
    assert!(!select_has_limit(&outer_no_limit));
    assert!(matches!(
        validate_select_limit(&outer_no_limit),
        Err(ValidationError::MissingLimit {
            context: "snippets"
        })
    ));

    // Fuzzy cast ::pdb.fuzzy(...) rejected for highlighting
    let mut fuzzy_cast = Query::select();
    fuzzy_cast
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(
            Expr::col(MockItems::Description).pdb_match_any(search::fuzzy("shose", 2).unwrap()),
        )
        .limit(5);
    assert!(select_has_fuzzy(&fuzzy_cast));
    assert_eq!(
        validate_select_for_snippet(&fuzzy_cast),
        Err(ValidationError::FuzzyHighlightingUnsupported)
    );

    // pdb.fuzzy_term(...) rejected for highlighting
    let mut fuzzy_term_sel = Query::select();
    fuzzy_term_sel
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_search(
            search::fuzzy_term("shose", FuzzyTermOptions::default().distance(1)).unwrap(),
        ))
        .limit(5);
    assert!(select_has_fuzzy(&fuzzy_term_sel));
    assert_eq!(
        validate_select_for_snippet(&fuzzy_term_sel),
        Err(ValidationError::FuzzyHighlightingUnsupported)
    );

    // pdb.match(..., distance => ...) rejected for highlighting
    let mut fuzzy_match = Query::select();
    fuzzy_match
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(
            Expr::col(MockItems::Description).pdb_search(
                search::match_query("shose", MatchOptions::default().distance(1)).unwrap(),
            ),
        )
        .limit(5);
    assert!(select_has_fuzzy(&fuzzy_match));
    assert_eq!(
        validate_select_for_snippet(&fuzzy_match),
        Err(ValidationError::FuzzyHighlightingUnsupported)
    );

    // Missing ParadeDB predicate rejected
    let mut plain = Query::select();
    plain.column(MockItems::Id).from(MockItems::Table).limit(5);
    assert!(matches!(
        validate_select_for_snippet(&plain),
        Err(ValidationError::MissingParadeDbPredicate {
            context: "snippets"
        })
    ));

    // pdb.parse fuzzy text is bound as $1 and must still reject highlighting
    let mut parse_fuzzy = Query::select();
    parse_fuzzy
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(
            Expr::col(MockItems::Description)
                .pdb_search(search::parse("shose~2", Default::default()).unwrap()),
        )
        .limit(5);
    assert!(select_has_fuzzy(&parse_fuzzy));
    assert_eq!(
        validate_select_for_snippet(&parse_fuzzy),
        Err(ValidationError::FuzzyHighlightingUnsupported)
    );

    // Phrase slop in pdb.parse is not fuzzy highlighting
    let mut parse_slop = Query::select();
    parse_slop
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(
            Expr::col(MockItems::Description)
                .pdb_search(search::parse("\"running shoes\"~2", Default::default()).unwrap()),
        )
        .limit(5);
    assert!(!select_has_fuzzy(&parse_slop));
    assert!(validate_select_for_snippet(&parse_slop).is_ok());

    // Unrelated bound strings that contain '~' must not be treated as fuzzy parse text
    let mut parse_with_tilde_tag = Query::select();
    parse_with_tilde_tag
        .column(MockItems::Id)
        .expr_as(
            search::snippet(
                MockItems::Description,
                SnippetOptions::default().start_tag("<mark>~"),
            )
            .unwrap(),
            "snippet",
        )
        .from(MockItems::Table)
        .and_where(
            Expr::col(MockItems::Description)
                .pdb_search(search::parse("shoes", Default::default()).unwrap()),
        )
        .limit(5);
    assert!(!select_has_fuzzy(&parse_with_tilde_tag));
    assert!(validate_select_limit(&parse_with_tilde_tag).is_ok());

    let mut parse_with_tilde_match = Query::select();
    parse_with_tilde_match
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(
            Expr::col(MockItems::Description)
                .pdb_search(search::parse("shoes", Default::default()).unwrap()),
        )
        .and_where(Expr::col(MockItems::Description).pdb_match_any("foo~bar"))
        .limit(5);
    assert!(!select_has_fuzzy(&parse_with_tilde_match));
    assert!(validate_select_for_snippet(&parse_with_tilde_match).is_ok());

    // pdb.parse_with_field fuzzy text is also bound and must reject highlighting
    let mut parse_with_field_fuzzy = Query::select();
    parse_with_field_fuzzy
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(
            Expr::col(MockItems::Description)
                .pdb_search(search::parse_with_field("shose~2", Default::default()).unwrap()),
        )
        .limit(5);
    assert!(select_has_fuzzy(&parse_with_field_fuzzy));
    assert_eq!(
        validate_select_for_snippet(&parse_with_field_fuzzy),
        Err(ValidationError::FuzzyHighlightingUnsupported)
    );

    // LIMIT mentioned only in a comment does not satisfy the top-level LIMIT rule
    let mut commented_limit = Query::select();
    commented_limit
        .expr(search::snippet(MockItems::Description, SnippetOptions::default()).unwrap())
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_match_any("shoes"))
        .and_where(Expr::cust("TRUE /* LIMIT 10 */"));
    assert!(!select_has_limit(&commented_limit));
    assert!(matches!(
        validate_select_limit(&commented_limit),
        Err(ValidationError::MissingLimit {
            context: "snippets"
        })
    ));
}

#[test]
fn snippet_positions_json_decode_and_select_helpers() {
    let json = serde_json::json!([[14, 19], [20, 25]]);
    assert_eq!(
        sea_query_paradedb::search::decode_snippet_positions(&json).unwrap(),
        vec![(14, 19), (20, 25)]
    );
    assert!(matches!(
        sea_query_paradedb::search::decode_snippet_positions(&serde_json::json!([[14]])),
        Err(ValidationError::InvalidSnippetPositions(_))
    ));

    let mut select = Query::select();
    select
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_match_any("shoes"))
        .limit(5);
    let expr = sea_query_paradedb::search::snippet_positions_json_expr(
        Expr::col(MockItems::Description),
        SnippetPositionsOptions::default().limit(1),
    )
    .unwrap();
    let (sql, _) = Query::select()
        .expr_as(expr, "positions")
        .from(MockItems::Table)
        .and_where(Expr::col(MockItems::Description).pdb_match_any("shoes"))
        .limit(5)
        .build(PostgresQueryBuilder);
    assert!(sql.contains("to_jsonb(pdb.snippet_positions("));
    assert!(
        sea_query_paradedb::search::snippet_for_select(
            &select,
            MockItems::Description,
            SnippetOptions::default()
        )
        .is_ok()
    );
}

#[test]
fn diagnostics_sql_builders_snapshots() {
    assert_snapshot!(diagnostics::indexes_query().sql, @"SELECT schemaname, tablename, indexname, indexrelid::bigint AS indexrelid, num_segments, total_docs FROM pdb.indexes()");
    assert_snapshot!(diagnostics::version_info_query().sql, @"SELECT version, build_mode FROM pdb.version_info()");
    assert_snapshot!(diagnostics::index_layer_info_query().sql, @"SELECT to_jsonb(t) AS row FROM pdb.index_layer_info AS t");

    assert_snapshot!(diagnostics::schema_query("search_idx").unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.schema($1::regclass) AS t");
    assert_snapshot!(diagnostics::index_fields_query("search_idx").unwrap().sql, @"SELECT pdb.index_fields($1::regclass)");
    assert_snapshot!(diagnostics::index_segments_query("search_idx").unwrap().sql, @"SELECT partition_name, segment_idx, segment_id, num_docs, num_deleted, max_doc FROM pdb.index_segments($1::regclass)");
    assert_snapshot!(diagnostics::index_info_query("search_idx", None).unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.index_info($1::regclass) AS t");
    assert_snapshot!(diagnostics::index_info_query("search_idx", Some(true)).unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.index_info($1::regclass, show_invisible => $2) AS t");
    assert_snapshot!(diagnostics::index_created_at_query("search_idx").unwrap().sql, @"SELECT pdb.index_created_at($1::regclass)::text");
    assert_snapshot!(diagnostics::index_created_by_query("search_idx").unwrap().sql, @"SELECT pdb.index_created_by($1::regclass)");

    let verify_full = diagnostics::verify_index_query(
        "search_idx",
        VerifyIndexOptions::default()
            .heapallindexed(true)
            .sample_rate(0.25)
            .report_progress(true)
            .verbose(true)
            .on_error_stop(true)
            .segment_ids([0, 2]),
    )
    .unwrap();
    assert_snapshot!(
        verify_full.sql,
        @"SELECT check_name, passed, details FROM pdb.verify_index($1::regclass, heapallindexed => $2, sample_rate => $3, report_progress => $4, verbose => $5, on_error_stop => $6, segment_ids => $7)"
    );
    assert_eq!(verify_full.values.len(), 7);

    let verify_all = diagnostics::verify_all_indexes_query(
        VerifyAllIndexesOptions::default()
            .schema_pattern("public")
            .index_pattern("search_%")
            .heapallindexed(true)
            .sample_rate(0.5)
            .report_progress(false)
            .on_error_stop(true),
    )
    .unwrap();
    assert_snapshot!(
        verify_all.sql,
        @"SELECT schemaname, indexname, check_name, passed, details FROM pdb.verify_all_indexes(schema_pattern => $1, index_pattern => $2, heapallindexed => $3, sample_rate => $4, report_progress => $5, on_error_stop => $6)"
    );
    assert_eq!(verify_all.values.len(), 6);

    assert_snapshot!(diagnostics::synonym_expansion_query("shop_syn_idx", "red sofa").unwrap().sql, @"SELECT position, token, alternatives FROM pdb.synonym_expansion($1::regclass, $2)");
    assert_snapshot!(diagnostics::vector_info_query("search_idx", "embedding").unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.vector_info($1::regclass, $2) AS t");
    assert_snapshot!(diagnostics::vector_config_query("search_idx", "embedding").unwrap().sql, @"SELECT index_oid::bigint AS index_oid, quantized, layers, bytes_per_row, settings_version FROM pdb.vector_config($1::regclass, $2)");
    assert_snapshot!(diagnostics::vector_clusters_query("search_idx", "embedding").unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.vector_clusters($1::regclass, $2) AS t");
    assert_snapshot!(diagnostics::vector_estimator_info_query("search_idx", "embedding", None).unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.vector_estimator_info($1::regclass, $2) AS t");
    let est_q = diagnostics::vector_estimator_info_query(
        "search_idx",
        "embedding",
        Some(&["[0.1,0.2,0.3]".to_owned()]),
    )
    .unwrap();
    assert_snapshot!(est_q.sql, @"SELECT to_jsonb(t) AS row FROM pdb.vector_estimator_info($1::regclass, $2, $3::text[]::pdb.vector[]) AS t");
    assert_snapshot!(diagnostics::vector_dims_query("[1,2,3]").unwrap().sql, @"SELECT pdb.vector_dims($1::pdb.vector)");

    let (dims_sql, _) = Query::select()
        .expr(diagnostics::vector_dims_expr(Expr::col(
            MockItems::Embedding,
        )))
        .from(MockItems::Table)
        .build(PostgresQueryBuilder);
    assert_snapshot!(dims_sql, @r#"SELECT pdb.vector_dims("embedding") FROM "mock_items""#);

    assert_snapshot!(diagnostics::merge_info_query("search_idx").unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.merge_info($1::regclass) AS t");
    assert_snapshot!(diagnostics::vacuum_info_query("search_idx").unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.vacuum_info($1::regclass) AS t");
    assert_snapshot!(diagnostics::layer_sizes_query("search_idx").unwrap().sql, @"SELECT to_jsonb(pdb.layer_sizes($1::regclass))");
    assert_snapshot!(diagnostics::background_layer_sizes_query("search_idx").unwrap().sql, @"SELECT to_jsonb(pdb.background_layer_sizes($1::regclass))");
    assert_snapshot!(diagnostics::combined_layer_sizes_query("search_idx").unwrap().sql, @"SELECT to_jsonb(pdb.combined_layer_sizes($1::regclass))");
    assert_snapshot!(diagnostics::storage_info_query("search_idx").unwrap().sql, @"SELECT block, max_offset FROM pdb.storage_info($1::regclass)");
    assert_snapshot!(diagnostics::page_info_query("search_idx", 0).unwrap().sql, @"SELECT to_jsonb(t) AS row FROM pdb.page_info($1::regclass, $2) AS t");
    assert_snapshot!(diagnostics::find_ctid_query("search_idx", "(0,1)").unwrap().sql, @"SELECT pdb.find_ctid($1::regclass, $2::tid)");
    assert_snapshot!(diagnostics::merge_lock_garbage_collect_query("search_idx").unwrap().sql, @"SELECT pid FROM pdb.merge_lock_garbage_collect($1::regclass) AS pid");

    assert_snapshot!(
        diagnostics::explain_sql("SELECT 1", ExplainOptions::default()).unwrap(),
        @"EXPLAIN SELECT 1"
    );
    assert_snapshot!(
        diagnostics::explain_sql(
            "SELECT id FROM mock_items",
            ExplainOptions::default()
                .analyze(true)
                .buffers(true)
                .costs(false)
                .verbose(true)
                .format(ExplainFormat::Json),
        )
        .unwrap(),
        @"EXPLAIN (ANALYZE, BUFFERS, COSTS false, VERBOSE, FORMAT JSON) SELECT id FROM mock_items"
    );
}

#[test]
fn diagnostics_validation_errors() {
    assert_eq!(
        diagnostics::schema_query("  "),
        Err(ValidationError::EmptyDiagnosticTarget("index"))
    );
    assert_eq!(
        diagnostics::vector_info_query("idx", ""),
        Err(ValidationError::EmptyDiagnosticTarget("field"))
    );
    assert_eq!(
        diagnostics::synonym_expansion_query("syn", " "),
        Err(ValidationError::EmptyDiagnosticTarget("query"))
    );
    assert_eq!(
        diagnostics::explain_sql("   ", ExplainOptions::default()),
        Err(ValidationError::EmptyDiagnosticTarget("statement"))
    );
    assert_eq!(
        diagnostics::explain_sql("SELECT 1", ExplainOptions::default().buffers(true)),
        Err(ValidationError::ExplainBuffersRequireAnalyze)
    );
    assert_eq!(
        diagnostics::explain_sql("EXPLAIN SELECT 1", ExplainOptions::default()),
        Err(ValidationError::ExplainStatementAlreadyExplained)
    );
    assert_eq!(
        diagnostics::explain_sql("SELECT 1; SELECT 2", ExplainOptions::default()),
        Err(ValidationError::ExplainMultipleStatements)
    );
    assert!(matches!(
        diagnostics::verify_index_query("idx", VerifyIndexOptions::default().sample_rate(1.5)),
        Err(ValidationError::InvalidSampleRate(_))
    ));
    assert!(matches!(
        diagnostics::verify_all_indexes_query(
            VerifyAllIndexesOptions::default().sample_rate(f64::NAN)
        ),
        Err(ValidationError::InvalidSampleRate(_))
    ));
    assert_eq!(
        diagnostics::page_info_query("idx", -1),
        Err(ValidationError::InvalidBlockNumber(-1))
    );
    assert!(matches!(
        diagnostics::find_ctid_query("idx", "0,1"),
        Err(ValidationError::InvalidCtid(_))
    ));
    assert!(matches!(
        diagnostics::find_ctid_query("idx", "(abc,1)"),
        Err(ValidationError::InvalidCtid(_))
    ));
}

#[derive(serde::Deserialize)]
struct ApiSpec {
    functions: BTreeMap<String, String>,
}

#[test]
fn api_json5_phase3_function_parity() {
    let raw = include_str!("../api.json5");
    let spec: ApiSpec = json5::from_str(raw).expect("valid api.json5");
    let expected = [
        ("FN_SCORE", FN_SCORE),
        ("FN_EXPLAIN_SCORE", FN_EXPLAIN_SCORE),
        ("FN_SNIPPET", FN_SNIPPET),
        ("FN_SNIPPETS", FN_SNIPPETS),
        ("FN_SNIPPET_POSITIONS", FN_SNIPPET_POSITIONS),
        ("FN_INDEXES", FN_INDEXES),
        ("FN_INDEX_CREATED_AT", FN_INDEX_CREATED_AT),
        ("FN_INDEX_SEGMENTS", FN_INDEX_SEGMENTS),
        ("FN_SYNONYM_EXPANSION", FN_SYNONYM_EXPANSION),
        ("FN_VERIFY_INDEX", FN_VERIFY_INDEX),
        ("FN_VERIFY_ALL_INDEXES", FN_VERIFY_ALL_INDEXES),
        ("FN_VECTOR_INFO", FN_VECTOR_INFO),
        ("FN_VECTOR_CONFIG", FN_VECTOR_CONFIG),
        ("FN_VECTOR_ESTIMATOR_INFO", FN_VECTOR_ESTIMATOR_INFO),
    ];
    for (key, value) in expected {
        assert_eq!(
            spec.functions.get(key).map(String::as_str),
            Some(value),
            "mismatch for {key}"
        );
    }
}

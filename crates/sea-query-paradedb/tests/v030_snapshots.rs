#![cfg(feature = "sea-query-1")]

use insta::assert_snapshot;
use sea_query::{Alias, Expr, ExprTrait, Order, PostgresQueryBuilder, Query};
use sea_query_paradedb::agg::{
    Agg, CardinalityFacet, DateHistogramFacet, FacetResult, FiltersFacet, HistogramFacet,
    MetricValue, PercentilesFacet, RangeFacet, StatsFacet, TermsFacet, TopHitsFacet,
};
use sea_query_paradedb::chunk;
use sea_query_paradedb::citus;
use sea_query_paradedb::diagnostics;
use sea_query_paradedb::expr::{FuzzyOptions, ParadeDbExpr};
use sea_query_paradedb::guc::{GucValue, ParadeDbGuc, PlannerWarningsLevel};
use sea_query_paradedb::hybrid::{self, Normalization, RrfBranch};
use sea_query_paradedb::indexing::{
    MaterializedViewIndexHelper, ParadeDbField, ParadeDbIndex, VectorField, VectorMetric,
    alter_extension_update_sql, create_composite_type, pdb_bit_type, pdb_halfvec_type,
    pdb_sparsevec_type, pgvector_to_pdb_vector_migration_sql,
};
use sea_query_paradedb::join::{
    JoinType, PartitionedJoinSpec, TopKThenJoinBuilder, lateral_unnest_sql,
};
use sea_query_paradedb::json::{
    JsonDynamicRules, JsonDynamicType, escape_json_key_dots, json_literal_dot_query,
};
use sea_query_paradedb::migrate_v1::rewrite_v1_sql;
use sea_query_paradedb::page::{
    DEFAULT_MAX_TOP_K_OFFSET, SearchAfter, SearchAfterKey, SortDirection, validate_offset,
};
use sea_query_paradedb::replication::{self, SubscriptionOptions};
use sea_query_paradedb::scoring::ScoreVisibility;
use sea_query_paradedb::search::{
    self, AutocompleteOptions, MultiMatchOperator, MultiMatchOptions, ParseOptions,
};
use sea_query_paradedb::tokenizer::{SimpleOptions, Tokenizer};
use sea_query_paradedb::vector::{
    PdbBitVec, PdbHalfVec, PdbSparseVec, UnfilteredAnnShape, VectorExplainMetrics,
    scalar_subquery_rhs,
};

#[test]
fn json_dynamic_and_indexing_helpers_snapshot() {
    let rules = JsonDynamicRules::new()
        .match_key("*_count", JsonDynamicType::I64)
        .match_key("/.*_(code|sku)/", JsonDynamicType::literal())
        .match_path("inventory.*.id", JsonDynamicType::U64)
        .match_path("/metrics[.].*/", JsonDynamicType::F64)
        .fallback_tokenizer(Tokenizer::simple(
            SimpleOptions::default().stemmer("english"),
        ))
        .alias("meta_dyn");

    let stmt = ParadeDbIndex::create("mock_items_v030_idx")
        .on("mock_items")
        .key("id")
        .field(ParadeDbField::json_dynamic("metadata", rules))
        .field(ParadeDbField::scalar_text_alias(
            "customer_id",
            "customer_id_text",
        ))
        .field(ParadeDbField::lower_literal("email"))
        .and_where(Expr::col(Alias::new("in_stock")).eq(true));

    assert!(stmt.partial_predicate().is_some());
    let sql = stmt.build_sql().unwrap();
    assert_snapshot!(
        sql,
        @r#"CREATE INDEX "mock_items_v030_idx" ON "mock_items" USING paradedb ("id", ("metadata"::pdb.json_dynamic('match_key(*_count)=i64', 'match_key(/.*_(code|sku)/)=literal', 'match_path(inventory.*.id)=u64', 'match_path(/metrics[.].*/)=f64', 'fallback_tokenizer=simple(stemmer=english)', 'alias=meta_dyn')), ("customer_id"::pdb.literal('alias=customer_id_text')), ((lower("email"))::pdb.literal)) WHERE "in_stock" = TRUE"#
    );

    assert_eq!(escape_json_key_dots("a.b"), r"a\.b");
    assert_eq!(
        json_literal_dot_query("metadata", "a.b", "ok"),
        r"metadata.a\.b:ok"
    );

    let comp = create_composite_type("extra_cols_t", &[("c1", "text"), ("c2", "bigint")]).unwrap();
    assert_eq!(
        comp,
        r#"CREATE TYPE "extra_cols_t" AS ("c1" text, "c2" bigint)"#
    );

    assert_eq!(
        alter_extension_update_sql(None).unwrap(),
        "ALTER EXTENSION pg_search UPDATE"
    );
    assert_eq!(
        alter_extension_update_sql(Some("0.28.5")).unwrap(),
        "ALTER EXTENSION pg_search UPDATE TO '0.28.5'"
    );

    let recreate = ParadeDbIndex::create("items_vec_idx")
        .on("items")
        .key("id")
        .vector(VectorField::col("embedding", VectorMetric::Cosine));
    let mig =
        pgvector_to_pdb_vector_migration_sql("items", "embedding", "items_vec_idx", 3, &recreate)
            .unwrap();
    assert_eq!(mig.len(), 3);
    assert!(mig[1].contains("TYPE pdb.vector(3)"));

    let mv = MaterializedViewIndexHelper::new("items_mv", "SELECT id, title FROM items", recreate);
    let mv_stmts = mv.build_sql().unwrap();
    assert_eq!(mv_stmts.len(), 2);
    assert!(mv_stmts[0].starts_with("CREATE MATERIALIZED VIEW \"items_mv\" AS"));
    assert_eq!(
        mv.refresh_sql(true).unwrap(),
        r#"REFRESH MATERIALIZED VIEW CONCURRENTLY "items_mv""#
    );

    assert_eq!(pdb_halfvec_type(128).unwrap(), "halfvec(128)");
    assert_eq!(pdb_sparsevec_type(1000).unwrap(), "sparsevec(1000)");
    assert_eq!(pdb_bit_type(64).unwrap(), "bit(64)");
}

#[test]
fn search_ux_multi_match_autocomplete_boolean_and_keyset_snapshot() {
    let mm = search::multi_match(
        [Alias::new("title"), Alias::new("description")],
        "running shoes",
        MultiMatchOptions::default()
            .operator(MultiMatchOperator::Any)
            .fuzzy(FuzzyOptions::new(1))
            .boosts([Some(2.0), None]),
    )
    .unwrap();
    let (mm_sql, _) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(mm)
        .limit(10)
        .build(PostgresQueryBuilder);
    assert!(mm_sql.contains(" OR "));
    assert!(mm_sql.contains("pdb.boost(2)"));
    assert!(mm_sql.contains("pdb.fuzzy(1)"));

    let ac = search::autocomplete(
        Alias::new("title"),
        "runn",
        AutocompleteOptions::default()
            .edge_ngram_alias("title_ngram")
            .max_expansion(50),
    )
    .unwrap();
    let (ac_sql, _) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(ac)
        .build(PostgresQueryBuilder);
    assert!(ac_sql.contains("pdb.alias('title_ngram')"));
    assert!(ac_sql.contains("pdb.phrase_prefix"));

    let bq = search::boolean()
        .must(Expr::col(Alias::new("description")).pdb_match_any("shoes"))
        .should(Expr::col(Alias::new("category")).pdb_term("footwear"))
        .should(Expr::col(Alias::new("category")).pdb_term("athletics"))
        .must_not(Expr::col(Alias::new("category")).pdb_term("clearance"))
        .build()
        .unwrap();
    let (bq_sql, _) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(bq)
        .build(PostgresQueryBuilder);
    assert!(bq_sql.contains("AND"));
    assert!(bq_sql.contains("OR"));
    assert!(bq_sql.contains("NOT"));

    let preview = search::tokenize_preview(
        "Running Shoes!",
        &Tokenizer::simple(SimpleOptions::default().stemmer("english")),
    )
    .unwrap();
    let (pv_sql, _) = Query::select().expr(preview).build(PostgresQueryBuilder);
    assert_eq!(
        pv_sql,
        "SELECT 'Running Shoes!'::pdb.simple('stemmer=english')::text[]"
    );

    let q1 = search::parse("shoes", ParseOptions::default()).unwrap();
    let q2 = search::parse("boots", ParseOptions::default()).unwrap();
    let combined = q1.or(q2).not();
    let (comb_sql, _) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("description")).pdb_search(combined))
        .build(PostgresQueryBuilder);
    assert!(comb_sql.contains("NOT"));
    assert!(comb_sql.contains("OR"));

    // ScoreVisibility & single-table score_sum / score_weighted
    assert!(search::score_with_visibility("id", ScoreVisibility::Omit).is_err());
    let sw = search::score_weighted(
        [("id", 2.0), ("alt_id", 0.5)],
        ScoreVisibility::PrivateIndex,
    )
    .unwrap();
    let (sw_sql, _) = Query::select().expr(sw).build(PostgresQueryBuilder);
    assert!(sw_sql.contains("2 * pdb.score"));
    assert!(sw_sql.contains("0.5 * pdb.score"));

    // Keyset SearchAfter & OFFSET cap
    assert!(validate_offset(DEFAULT_MAX_TOP_K_OFFSET, DEFAULT_MAX_TOP_K_OFFSET).is_ok());
    assert!(validate_offset(DEFAULT_MAX_TOP_K_OFFSET + 1, DEFAULT_MAX_TOP_K_OFFSET).is_err());
    let after = SearchAfter::new()
        .key(
            Expr::col(Alias::new("rating")),
            SortDirection::Desc,
            SearchAfterKey::Int(4),
        )
        .key(
            Expr::col(Alias::new("id")),
            SortDirection::Asc,
            SearchAfterKey::Int(42),
        );
    let (ks_sql, ks_vals) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(after.to_expr().unwrap())
        .build(PostgresQueryBuilder);
    assert!(ks_sql.contains("rating"));
    assert_eq!(ks_vals.0.len(), 3);

    // CASE Top-K UNION ALL & external_index_and
    let mut b1 = Query::select();
    b1.column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("category")).pdb_term("a"))
        .order_by(Alias::new("id"), Order::Asc)
        .limit(5);
    let mut b2 = Query::select();
    b2.column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("category")).pdb_term("b"))
        .order_by(Alias::new("id"), Order::Asc)
        .limit(5);
    let (case_sql, case_vals) = search::case_order_union_all(vec![b1, b2], 5).unwrap();
    assert!(case_sql.contains("UNION ALL"));
    assert_eq!(case_vals.0.len(), 4);

    let ext = search::external_index_and(
        Expr::col(Alias::new("description")).pdb_match_any("shoes"),
        Expr::cust("path <@ 'top.footwear'::ltree"),
    );
    let (ext_sql, _) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(ext)
        .build(PostgresQueryBuilder);
    assert!(ext_sql.contains("ltree"));
}

#[test]
fn facets_filters_and_typed_decoders() {
    let filters = Agg::filters([
        (
            "electronics_count",
            Expr::col(Alias::new("category")).pdb_term("electronics"),
        ),
        (
            "footwear_count",
            Expr::col(Alias::new("category")).pdb_term("footwear"),
        ),
    ])
    .unwrap();
    let mut sel = Query::select();
    for (alias, expr) in filters.to_select_exprs().unwrap() {
        sel.expr_as(expr, Alias::new(alias));
    }
    sel.from(Alias::new("mock_items"));
    let (sql, _) = sel.build(PostgresQueryBuilder);
    assert!(sql.contains("FILTER (WHERE"));
    assert!(sql.contains("electronics_count"));
    assert!(sql.contains("footwear_count"));

    let terms: TermsFacet =
        serde_json::from_value(serde_json::json!({"buckets": [{"key": "shoes", "doc_count": 4}]}))
            .unwrap();
    assert_eq!(terms.buckets[0].doc_count, 4);
    let range: RangeFacet = serde_json::from_value(
        serde_json::json!({"buckets": [{"from": 0.0, "to": 10.0, "doc_count": 2}]}),
    )
    .unwrap();
    assert_eq!(range.buckets[0].doc_count, 2);
    let hist: HistogramFacet =
        serde_json::from_value(serde_json::json!({"buckets": [{"key": 10.0, "doc_count": 5}]}))
            .unwrap();
    assert_eq!(hist.buckets[0].key, 10.0);
    let dhist: DateHistogramFacet = serde_json::from_value(serde_json::json!({"buckets": [{"key": 1700000000000_i64, "key_as_string": "2023-11-14", "doc_count": 1}]})).unwrap();
    assert_eq!(dhist.buckets[0].doc_count, 1);
    let metric: MetricValue = serde_json::from_value(serde_json::json!({"value": 4.5})).unwrap();
    assert_eq!(metric.value, Some(4.5));
    let stats: StatsFacet = serde_json::from_value(
        serde_json::json!({"count": 3, "min": 1.0, "max": 5.0, "avg": 3.0, "sum": 9.0}),
    )
    .unwrap();
    assert_eq!(stats.count, 3);
    let pct: PercentilesFacet =
        serde_json::from_value(serde_json::json!({"values": {"50.0": 3.0, "95.0": 5.0}})).unwrap();
    assert_eq!(pct.values.get("95.0"), Some(&Some(5.0)));
    let card: CardinalityFacet = serde_json::from_value(serde_json::json!({"value": 7})).unwrap();
    assert_eq!(card.value, 7);
    let th: TopHitsFacet = serde_json::from_value(
        serde_json::json!({"hits": [{"sort": [1], "docvalue_fields": {"id": 1}}]}),
    )
    .unwrap();
    assert_eq!(th.hits.len(), 1);
    let ff: FiltersFacet =
        serde_json::from_value(serde_json::json!({"buckets": [{"name": "a", "doc_count": 2}]}))
            .unwrap();
    assert_eq!(ff.buckets[0].doc_count, 2);
    let parsed_enum: FacetResult =
        serde_json::from_value(serde_json::json!({"value": 9.0})).unwrap();
    assert!(matches!(
        parsed_enum,
        FacetResult::Metric(_) | FacetResult::Cardinality(_)
    ));
}

#[test]
fn chunked_vector_hybrid_linear_and_halfvec_types() {
    assert_eq!(UnfilteredAnnShape::default(), UnfilteredAnnShape::PdbAll);

    let chunk_stmt = chunk::nearest_documents(
        "document_chunks",
        "document_id",
        "embedding",
        VectorMetric::Cosine,
        vec![1.0_f32, 0.0, 0.0],
        5,
    )
    .unwrap();
    let (chunk_sql, _) = chunk_stmt.build(PostgresQueryBuilder);
    assert!(chunk_sql.contains("MIN("));
    assert!(chunk_sql.contains("IS NOT NULL"));
    assert!(chunk_sql.contains("GROUP BY"));
    assert!(chunk_sql.contains("NULLS LAST"));

    // Scalar subquery vector RHS
    let mut sub = Query::select();
    sub.column(Alias::new("embedding"))
        .from(Alias::new("items"))
        .and_where(Expr::col(Alias::new("id")).eq(1));
    let sub_rhs = scalar_subquery_rhs(sub);
    let dist = Expr::col(Alias::new("embedding"))
        .try_cosine_distance(sub_rhs)
        .unwrap();
    let (sub_sql, _) = Query::select().expr(dist).build(PostgresQueryBuilder);
    assert!(sub_sql.contains("SELECT \"embedding\" FROM \"items\""));

    // halfvec, sparsevec, bit
    let hv = PdbHalfVec::new_checked(vec![0.1, 0.2, 0.3], 3).unwrap();
    assert_eq!(hv.to_literal().unwrap(), "[0.1,0.2,0.3]");
    assert!(PdbHalfVec::new_checked(vec![0.1], 3).is_err());
    let sv = PdbSparseVec::new(5, vec![(1, 0.5), (4, 1.2)]).unwrap();
    assert_eq!(sv.to_literal(), "{1:0.5,4:1.2}/5");
    let bv = PdbBitVec::new("1010", 4).unwrap();
    let (bv_sql, _) = Query::select()
        .expr(bv.hamming_distance_from(Alias::new("bits")))
        .build(PostgresQueryBuilder);
    assert!(bv_sql.contains("<~>"));

    // VectorExplainMetrics parser
    let sample_plan = "Custom Scan (ParadeDB Base Scan)\n  Vector Search:\n    Segments: 3\n    Clusters Probed: 12\n    Stop Reason: adaptive_threshold\n    Rows Scored: 420";
    let metrics = VectorExplainMetrics::parse_from_explain(sample_plan);
    assert_eq!(metrics.segments, Some(3));
    assert_eq!(metrics.clusters_probed, Some(12));
    assert_eq!(metrics.stop_reason.as_deref(), Some("adaptive_threshold"));
    assert_eq!(metrics.rows_scored, Some(420));

    // Linear fusion (MinMax + ZScore) and 3-branch RRF with recency
    let (lin_sql, _) = hybrid::linear()
        .from(Alias::new("mock_items"))
        .key(Alias::new("id"))
        .column(Alias::new("description"))
        .normalization(Normalization::MinMax)
        .shared_filter(Expr::col(Alias::new("in_stock")).eq(true))
        .text(
            RrfBranch::bm25()
                .match_any(Alias::new("description"), "shoes")
                .limit(100)
                .weight(0.6),
        )
        .vector(
            RrfBranch::cosine(Alias::new("embedding"), vec![1.0_f32, 0.0, 0.0])
                .limit(100)
                .weight(0.4),
        )
        .limit(10)
        .build_sql()
        .unwrap();
    assert!(lin_sql.contains("MIN(raw_score) OVER ()"));
    assert!(lin_sql.contains("_pdb_linear_fused"));

    let (rrf3_sql, _) = hybrid::rrf()
        .from(Alias::new("mock_items"))
        .key(Alias::new("id"))
        .text(
            RrfBranch::bm25()
                .match_any(Alias::new("description"), "shoes")
                .limit(100),
        )
        .vector(RrfBranch::cosine(Alias::new("embedding"), vec![1.0_f32, 0.0, 0.0]).limit(100))
        .branch(
            "fresh",
            RrfBranch::recency(Alias::new("created_at"))
                .limit(100)
                .weight(0.3),
        )
        .limit(10)
        .build_sql()
        .unwrap();
    assert!(rrf3_sql.contains("\"fresh\""));
    assert!(rrf3_sql.contains("created_at"));
}

#[test]
fn gucs_citus_replication_v1_rewrite_joins_and_ops() {
    assert!(ParadeDbGuc::ALL.len() >= 55);
    assert_eq!(
        ParadeDbGuc::PlannerWarnings
            .set_local_sql(&GucValue::PlannerWarnings(PlannerWarningsLevel::Error))
            .unwrap(),
        "SET LOCAL paradedb.planner_warnings = 'error'"
    );
    assert_eq!(
        ParadeDbGuc::EnableConnectBanner.show_sql(),
        "SHOW pdb.enable_connect_banner"
    );

    let citus_stmts = citus::create_paradedb_index_after_distribute(
        "articles",
        "author_id",
        "CREATE INDEX articles_idx ON articles USING paradedb (id, title)",
    )
    .unwrap();
    assert_eq!(citus_stmts.len(), 2);
    assert!(
        citus::assert_citus_explain(
            "Custom Scan (Citus Adaptive)\n  -> Custom Scan (ParadeDB Base Scan)"
        )
        .is_ok()
    );

    let pub_sql = replication::create_publication_sql("p1", &["items"]).unwrap();
    assert!(pub_sql.contains("CREATE PUBLICATION"));
    let sub_sql = replication::create_subscription_sql(
        "s1",
        "host=primary dbname=app",
        "p1",
        &SubscriptionOptions::default(),
    )
    .unwrap();
    assert!(sub_sql.contains("CREATE SUBSCRIPTION"));
    assert!(
        replication::subscription_bootstrap_status_sql("s1")
            .unwrap()
            .contains("pg_subscription_rel")
    );
    assert!(replication::replication_lag_sql().contains("pg_stat_subscription"));

    let v1 = rewrite_v1_sql(
        "CREATE INDEX idx ON t USING bm25 (id) WITH (key_field='id'); SELECT paradedb.score(id), paradedb.version() FROM t WHERE id @@@ paradedb.term('description', 'shoes')",
    );
    assert!(v1.rewritten.contains("USING paradedb"));
    assert!(v1.rewritten.contains("pdb.score(id)"));
    assert!(v1.rewritten.contains("pdb.version_info()"));
    assert!(v1.rewritten.contains("description === 'shoes'"));
    assert!(!v1.notes.is_empty());

    let mut inner = Query::select();
    inner
        .column(Alias::new("id"))
        .from(Alias::new("items"))
        .limit(10);
    let (tkj_sql, _) =
        TopKThenJoinBuilder::new("top_hits", inner, "users", "top_hits.id = users.id")
            .join_type(JoinType::Left)
            .build_sql()
            .unwrap();
    assert!(tkj_sql.contains("AS MATERIALIZED"));
    assert_eq!(
        lateral_unnest_sql("tags", "t", "tag").unwrap(),
        r#"LEFT JOIN LATERAL unnest("tags") AS "t"("tag") ON TRUE"#
    );
    let pspec = PartitionedJoinSpec::new("orders", "items", ["tenant_id"]).unwrap();
    let pidx = pspec
        .apply_to_index(ParadeDbIndex::create("o_idx").on("orders").key("id"))
        .build_sql()
        .unwrap();
    assert!(pidx.contains("partition_by = 'tenant_id'"));

    assert_eq!(
        diagnostics::readiness_probe_sql(),
        "SELECT pdb.version_info()"
    );
    assert!(
        diagnostics::index_progress_sql(Some("idx_v2"))
            .unwrap()
            .contains("pg_stat_progress_create_index")
    );
    assert!(
        diagnostics::vacuum_analyze_sql("mock_items")
            .unwrap()
            .contains("VACUUM (ANALYZE)")
    );
}

#[test]
fn tokenize_preview_renders_pdb_tokenize() {
    use sea_query_paradedb::search::tokenize_preview;
    let tok = sea_query_paradedb::tokenizer::Tokenizer::simple(Default::default());
    let expr = tokenize_preview("running shoes", &tok).unwrap();
    let (sql, _) = Query::select().expr(expr).build(PostgresQueryBuilder);
    assert!(sql.contains("::pdb.simple"));
}

#[test]
fn v030_insta_inline_snapshots() {
    use sea_query_paradedb::citus::create_distributed_table;
    use sea_query_paradedb::guc::{GucValue, ParadeDbGuc, set_local_sql};
    use sea_query_paradedb::json::{JsonDynamicRules, JsonDynamicType};
    use sea_query_paradedb::migrate_v1::rewrite_v1_sql;
    use sea_query_paradedb::replication::create_publication_sql;

    let rules_sql = JsonDynamicRules::new()
        .match_key("*_count", JsonDynamicType::I64)
        .match_path("inventory.*.id", JsonDynamicType::U64)
        .to_sql_cast()
        .unwrap();
    insta::assert_snapshot!(
        rules_sql,
        @"pdb.json_dynamic('match_key(*_count)=i64', 'match_path(inventory.*.id)=u64')"
    );

    let guc_sql =
        set_local_sql(ParadeDbGuc::PlannerWarnings, GucValue::Text("error".into())).unwrap();
    insta::assert_snapshot!(guc_sql, @"SET LOCAL paradedb.planner_warnings = 'error'");

    let citus_sql = create_distributed_table("mock_items", "tenant_id").unwrap();
    insta::assert_snapshot!(citus_sql, @"SELECT create_distributed_table('mock_items', 'tenant_id')");

    let pub_sql = create_publication_sql("paradedb_pub", &["mock_items"]).unwrap();
    insta::assert_snapshot!(pub_sql, @r#"CREATE PUBLICATION "paradedb_pub" FOR TABLE "mock_items""#);

    let rewritten = rewrite_v1_sql(
        "SELECT paradedb.score(id) FROM mock_items WHERE id @@@ paradedb.term('description', 'shoes')",
    );
    insta::assert_snapshot!(
        rewritten.rewritten,
        @"SELECT pdb.score(id) FROM mock_items WHERE description === 'shoes'"
    );
}

#[test]
fn v030_validation_error_edge_cases() {
    use sea_query_paradedb::agg::Agg;
    use sea_query_paradedb::citus::create_distributed_table;
    use sea_query_paradedb::error::ValidationError;
    use sea_query_paradedb::guc::{GucValue, ParadeDbGuc, set_local_sql};
    use sea_query_paradedb::page::{DEFAULT_MAX_TOP_K_OFFSET, validate_offset};
    use sea_query_paradedb::replication::create_publication_sql;
    use sea_query_paradedb::scoring::{ScoreVisibility, score_with_visibility};
    use sea_query_paradedb::search::{
        MultiMatchOptions, boolean, case_order_union_all, multi_match,
    };

    assert!(matches!(
        set_local_sql(
            ParadeDbGuc::VectorClusterMaxProbe,
            GucValue::Float(f64::NAN)
        ),
        Err(ValidationError::InvalidGucValue { .. })
    ));
    assert!(matches!(
        set_local_sql(
            ParadeDbGuc::VectorClusterMaxProbe,
            GucValue::Float(f64::INFINITY)
        ),
        Err(ValidationError::InvalidGucValue { .. })
    ));
    assert!(matches!(
        score_with_visibility(Alias::new("id"), ScoreVisibility::Omit),
        Err(ValidationError::ScoreOmittedByVisibility)
    ));
    assert!(matches!(
        validate_offset(1001, DEFAULT_MAX_TOP_K_OFFSET),
        Err(ValidationError::OffsetExceedsCap {
            offset: 1001,
            max: 1000
        })
    ));
    assert!(matches!(
        Agg::filters(std::iter::empty::<(&str, Expr)>()),
        Err(ValidationError::EmptyFiltersAgg)
    ));
    assert!(matches!(
        multi_match(Vec::<Alias>::new(), "shoes", MultiMatchOptions::default()),
        Err(ValidationError::EmptyMultiMatchFields)
    ));
    assert!(matches!(
        boolean().build(),
        Err(ValidationError::EmptyBooleanQuery)
    ));
    assert!(matches!(
        case_order_union_all(Vec::new(), 10),
        Err(ValidationError::EmptyCaseOrderValues)
    ));
    assert!(matches!(
        create_distributed_table("", "tenant_id"),
        Err(ValidationError::InvalidIdentifier(_))
    ));
    assert!(matches!(
        create_publication_sql("", &["items"]),
        Err(ValidationError::InvalidIdentifier(_))
    ));
}

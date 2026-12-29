#![cfg(feature = "sea-query-1")]

use sea_query::{
    Alias, Expr, ExprTrait, IntoColumnRef, NullOrdering, Order, PostgresQueryBuilder, Query,
};
use sea_query_paradedb::agg::{
    self, Agg, AggOrder, AggregateVisibility, FN_AGG, FN_COMBINE_AGG,
    validate_select_agg_visibility,
};
use sea_query_paradedb::error::ValidationError;
use sea_query_paradedb::expr::ParadeDbExpr;
use sea_query_paradedb::hybrid::{self, DEFAULT_RRF_K, RrfBranch};
use sea_query_paradedb::indexing::{VectorMetric, VectorOpClass};
use sea_query_paradedb::join::{self, JoinPushdown, JoinScoreOrder, JoinType, JoinVectorOrder};
use sea_query_paradedb::scoring::{self, validate_select_limit};
use sea_query_paradedb::search;
use sea_query_paradedb::vector::{
    self, MAX_FIELD_TOP_K_KEYS, MAX_VECTOR_TIEBREAKERS, OP_COSINE_DISTANCE, OP_INNER_PRODUCT,
    OP_L2_DISTANCE, UnfilteredAnnShape, validate_field_top_k_keys, validate_no_score_and_vector,
    validate_select_vector_order,
};
use serde_json::json;

#[test]
fn agg_all_typed_builders_render_valid_json() {
    assert_eq!(Agg::filter_all().to_json().unwrap(), json!({"filter": "*"}));

    let terms: Agg = Agg::terms("category")
        .size(10)
        .min_doc_count(2)
        .missing("unknown")
        .order_by_count(AggOrder::Desc)
        .agg("avg_rating", Agg::avg("rating"))
        .into();
    assert_eq!(
        terms.to_json().unwrap(),
        json!({
            "terms": {
                "field": "category",
                "size": 10,
                "min_doc_count": 2,
                "missing": "unknown",
                "order": { "_count": "desc" }
            },
            "aggs": {
                "avg_rating": { "avg": { "field": "rating" } }
            }
        })
    );

    let range: Agg = Agg::range("rating")
        .named_bucket("low", None, Some(3.0))
        .named_bucket("high", Some(3.0), None)
        .keyed(true)
        .into();
    assert_eq!(
        range.to_json().unwrap(),
        json!({
            "range": {
                "field": "rating",
                "ranges": [
                    { "key": "low", "to": 3.0 },
                    { "key": "high", "from": 3.0 }
                ],
                "keyed": true
            }
        })
    );

    let hist: Agg = Agg::histogram("rating", 1.0)
        .min_doc_count(0)
        .offset(0.5)
        .extended_bounds(1.0, 5.0)
        .hard_bounds(0.0, 6.0)
        .keyed(false)
        .into();
    assert!(hist.to_json_string().unwrap().contains("\"histogram\""));

    let date_hist: Agg = Agg::date_histogram("created_at", "1d")
        .time_zone("UTC")
        .offset("+1h")
        .min_doc_count(1)
        .into();
    assert!(
        date_hist
            .to_json_string()
            .unwrap()
            .contains("\"fixed_interval\":\"1d\"")
    );

    let cal_hist: Agg = Agg::date_histogram_calendar("created_at", "month").into();
    assert!(
        cal_hist
            .to_json_string()
            .unwrap()
            .contains("\"calendar_interval\":\"month\"")
    );

    assert_eq!(
        Agg::avg("rating").to_json().unwrap(),
        json!({"avg": {"field": "rating"}})
    );
    assert_eq!(
        Agg::sum("rating").to_json().unwrap(),
        json!({"sum": {"field": "rating"}})
    );
    assert_eq!(
        Agg::min("rating").to_json().unwrap(),
        json!({"min": {"field": "rating"}})
    );
    assert_eq!(
        Agg::max("rating").to_json().unwrap(),
        json!({"max": {"field": "rating"}})
    );
    assert_eq!(
        Agg::count("id").to_json().unwrap(),
        json!({"value_count": {"field": "id"}})
    );
    assert_eq!(
        Agg::value_count("id").to_json().unwrap(),
        json!({"value_count": {"field": "id"}})
    );
    assert_eq!(
        Agg::stats("rating").to_json().unwrap(),
        json!({"stats": {"field": "rating"}})
    );

    let pct: Agg = Agg::percentiles("rating")
        .percents([50.0, 95.0, 99.0])
        .keyed(true)
        .into();
    assert!(pct.to_json_string().unwrap().contains("\"percentiles\""));

    let card: Agg = Agg::cardinality("category")
        .precision_threshold(1000)
        .into();
    assert!(card.to_json_string().unwrap().contains("\"cardinality\""));

    let top: Agg = Agg::top_hits()
        .size(3)
        .from(0)
        .sort_desc("rating")
        .docvalue_fields(["id", "category"])
        .into();
    assert!(top.to_json_string().unwrap().contains("\"top_hits\""));

    let raw = Agg::raw(json!({"terms": {"field": "metadata.color"}}));
    assert!(raw.validate().is_ok());
}

#[test]
fn agg_window_inlines_escaped_json_and_standalone_binds_param() {
    // Standalone pdb.agg binds JSON as $1::jsonb (both default Transaction and explicit Raw)
    let standalone_tx = agg::agg(
        Agg::terms("category").size(5),
        AggregateVisibility::Transaction,
    )
    .into_expr();
    let (tx_sql, tx_values) = Query::select()
        .expr_as(standalone_tx, Alias::new("facets"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("category")).pdb_term("electronics"))
        .build(PostgresQueryBuilder);
    assert!(
        tx_sql.contains(&format!("{FN_AGG}($1::jsonb)")),
        "sql={tx_sql}"
    );
    assert_eq!(tx_values.0.len(), 2);

    let standalone = agg::agg(Agg::filter_all(), AggregateVisibility::Raw).into_expr();
    let (sql, values) = Query::select()
        .expr_as(standalone, Alias::new("total"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("category")).pdb_term("electronics"))
        .build(PostgresQueryBuilder);
    assert!(
        sql.contains(&format!("{FN_AGG}($1::jsonb, 'raw')")),
        "sql={sql}"
    );
    assert_eq!(values.0.len(), 2);

    // Window pdb.agg(...) OVER () inlines JSON and escapes single quotes
    let quoted_facet = agg::agg(
        Agg::terms("metadata.color").missing("O'Brien"),
        AggregateVisibility::Threshold,
    )
    .filter(Expr::col(Alias::new("in_stock")).eq(true))
    .over();
    let (wsql, wvals) = Query::select()
        .column(Alias::new("id"))
        .expr_as(quoted_facet, Alias::new("color_facets"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("category")).pdb_term("footwear"))
        .limit(10)
        .build(PostgresQueryBuilder);
    assert!(
        wsql.contains("O''Brien"),
        "single quote must be escaped: {wsql}"
    );
    assert!(wsql.contains("'threshold') FILTER (WHERE"), "wsql={wsql}");
    assert!(wsql.contains("OVER ()"), "wsql={wsql}");
    assert_eq!(wvals.0.len(), 3); // true, "footwear", 10
}

#[test]
fn combine_agg_renders_grouped_facet_and_rejects_filter_agg() {
    let err = agg::combine_agg(agg::agg_default(Agg::filter_all())).unwrap_err();
    assert_eq!(err, ValidationError::CombineAggRejectsFilter);

    let total = agg::combine_agg(agg::agg(
        Agg::value_count("id"),
        AggregateVisibility::Transaction,
    ))
    .unwrap()
    .over();

    let (sql, _) = Query::select()
        .column(Alias::new("in_stock"))
        .expr_as(total, Alias::new("total"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("shoes"))
        .group_by_col(Alias::new("in_stock"))
        .build(PostgresQueryBuilder);

    assert!(
        sql.contains(&format!("{FN_COMBINE_AGG}({FN_AGG}("))
            && sql.contains("pdb.combine_agg(pdb.agg("),
        "sql={sql}"
    );
    assert!(sql.contains("value_count"), "sql={sql}");
    assert!(sql.contains("OVER ()"), "sql={sql}");
}

#[test]
fn mixed_agg_visibility_is_rejected() {
    let mut select = Query::select();
    select
        .column(Alias::new("id"))
        .expr_as(
            agg::agg(Agg::filter_all(), AggregateVisibility::Transaction).over(),
            Alias::new("c1"),
        )
        .expr_as(
            agg::agg(Agg::terms("category"), AggregateVisibility::Raw).over(),
            Alias::new("c2"),
        )
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("id")).pdb_search(search::all()))
        .limit(10);

    let err = validate_select_agg_visibility(&select).unwrap_err();
    assert!(
        matches!(err, ValidationError::MixedAggregateVisibility { .. }),
        "got {err:?}"
    );
    assert!(matches!(
        validate_select_limit(&select),
        Err(ValidationError::MixedAggregateVisibility { .. })
    ));

    // Matching visibility succeeds
    let mut ok_select = Query::select();
    ok_select
        .column(Alias::new("id"))
        .expr_as(
            agg::agg(Agg::filter_all(), AggregateVisibility::Raw).over(),
            Alias::new("c1"),
        )
        .expr_as(
            agg::agg(Agg::terms("category"), AggregateVisibility::Raw).over(),
            Alias::new("c2"),
        )
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("id")).pdb_search(search::all()))
        .limit(10);
    assert!(validate_select_agg_visibility(&ok_select).is_ok());
}

#[test]
fn invalid_agg_specs_return_validation_error() {
    assert!(matches!(
        Agg::avg("").validate(),
        Err(ValidationError::InvalidAggSpec(_))
    ));
    assert!(matches!(
        Agg::from(Agg::terms("cat").size(0)).validate(),
        Err(ValidationError::InvalidAggSpec(_))
    ));
    assert!(matches!(
        Agg::from(Agg::range("r")).validate(),
        Err(ValidationError::InvalidAggSpec(_))
    ));
    assert!(matches!(
        Agg::from(Agg::histogram("r", 0.0)).validate(),
        Err(ValidationError::InvalidAggSpec(_))
    ));
    assert!(matches!(
        Agg::from(Agg::percentiles("r").percents([101.0])).validate(),
        Err(ValidationError::InvalidAggSpec(_))
    ));
    assert!(matches!(
        Agg::raw(json!([1, 2])).validate(),
        Err(ValidationError::InvalidAggSpec(_))
    ));
    assert!(matches!(
        Agg::filter_all().agg("", Agg::avg("r")).validate(),
        Err(ValidationError::InvalidAggSpec(_))
    ));
}

#[test]
fn vector_distance_operators_and_opclasses_render_cleanly() {
    let l2 = Expr::col(Alias::new("embedding")).l2_distance([1.0_f32, 2.0, 3.0]);
    let cos = Expr::col(Alias::new("embedding")).cosine_distance(vec![0.1_f32, 0.2, 0.3]);
    let ip = Expr::col(Alias::new("embedding")).inner_product(&[0.5_f32, -0.5][..]);
    let pgv = vector::distance_with_opclass(
        Alias::new("embedding"),
        VectorMetric::Cosine,
        VectorOpClass::PgVector,
        vec![1.0_f32, 0.0],
    )
    .unwrap();

    let (sql, values) = Query::select()
        .expr_as(l2, Alias::new("d_l2"))
        .expr_as(cos, Alias::new("d_cos"))
        .expr_as(ip, Alias::new("d_ip"))
        .expr_as(pgv, Alias::new("d_pgv"))
        .from(Alias::new("mock_items"))
        .build(PostgresQueryBuilder);

    assert!(
        sql.contains(OP_L2_DISTANCE) && sql.contains("<->"),
        "sql={sql}"
    );
    assert!(
        sql.contains(OP_COSINE_DISTANCE) && sql.contains("<=>"),
        "sql={sql}"
    );
    assert!(
        sql.contains(OP_INNER_PRODUCT) && sql.contains("<#>"),
        "sql={sql}"
    );
    assert!(sql.contains("::pdb.vector"), "sql={sql}");
    assert!(sql.contains("::vector"), "sql={sql}");
    assert_eq!(values.0.len(), 4);

    // Scalar subquery RHS
    let mut sub = Query::select();
    sub.column(Alias::new("embedding"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("id")).eq(42));
    let sub_dist =
        vector::distance_subquery(Alias::new("embedding"), VectorMetric::Cosine, sub).unwrap();
    let (sub_sql, _) = Query::select()
        .expr(sub_dist)
        .from(Alias::new("mock_items"))
        .build(PostgresQueryBuilder);
    assert!(sub_sql.contains("<=> (SELECT"), "sub_sql={sub_sql}");

    // Invalid vectors rejected
    assert!(matches!(
        vector::l2_distance(Alias::new("e"), Vec::<f32>::new()),
        Err(ValidationError::InvalidVector(_))
    ));
    assert!(matches!(
        vector::cosine_distance(Alias::new("e"), vec![f32::NAN]),
        Err(ValidationError::InvalidVector(_))
    ));
    assert!(matches!(
        vector::inner_product(Alias::new("e"), vec![0.0_f32; 16_001]),
        Err(ValidationError::InvalidVector(_))
    ));
}

#[test]
fn vector_unfiltered_ann_both_shapes_and_outer_threshold() {
    let shape_a = vector::unfiltered_ann_select(
        Alias::new("mock_items"),
        Alias::new("id"),
        Alias::new("embedding"),
        VectorMetric::Cosine,
        vec![1.0_f32, 2.0, 3.0],
        UnfilteredAnnShape::NoWhere,
        5,
    )
    .unwrap();
    let (sql_a, _) = shape_a.build(PostgresQueryBuilder);
    assert!(!sql_a.contains("WHERE"), "Shape A omits WHERE: {sql_a}");
    assert!(sql_a.contains("ASC NULLS LAST"), "sql_a={sql_a}");
    assert!(sql_a.contains("LIMIT"), "sql_a={sql_a}");

    let shape_b = vector::unfiltered_ann_select(
        Alias::new("mock_items"),
        Alias::new("id"),
        Alias::new("embedding"),
        VectorMetric::Cosine,
        vec![1.0_f32, 2.0, 3.0],
        UnfilteredAnnShape::PdbAll,
        5,
    )
    .unwrap();
    let (sql_b, _) = shape_b.build(PostgresQueryBuilder);
    assert!(
        sql_b.contains("@@@ pdb.all()"),
        "Shape B uses pdb.all(): {sql_b}"
    );
    assert!(sql_b.contains("ASC NULLS LAST"), "sql_b={sql_b}");

    // Outer-query distance threshold must filter AND re-apply ORDER BY distance ASC
    let outer = vector::filter_distance_threshold(shape_b, "distance", 0.35, false).unwrap();
    let (outer_sql, _) = outer.build(PostgresQueryBuilder);
    assert!(outer_sql.contains("FROM (SELECT"), "outer_sql={outer_sql}");
    assert!(
        outer_sql.contains("\"pdb_vector_candidates\".\"distance\" <"),
        "outer_sql={outer_sql}"
    );
    assert!(
        outer_sql.contains("ORDER BY \"pdb_vector_candidates\".\"distance\" ASC"),
        "outer query must re-apply ORDER BY distance ASC: {outer_sql}"
    );

    // Non-finite threshold rejected
    let err = vector::filter_distance_threshold(shape_a, "distance", f64::NAN, true).unwrap_err();
    assert!(matches!(err, ValidationError::InvalidDistanceThreshold(_)));
}

#[test]
fn vector_order_rules_and_score_plus_vector_rejection() {
    let dist = Expr::col(Alias::new("embedding")).cosine_distance(vec![1.0_f32, 2.0]);

    // Score + vector rejected
    let mut mixed = Query::select();
    mixed
        .column(Alias::new("id"))
        .expr_as(scoring::score(Alias::new("id")), Alias::new("score"))
        .from(Alias::new("mock_items"))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("shoes"))
        .limit(10);
    let err =
        vector::order_by_distance(&mut mixed, dist.clone(), [Alias::new("id")], 10).unwrap_err();
    assert_eq!(err, ValidationError::ScoreAndVectorOrderUnsupported);

    // Also rejected when forced onto SelectStatement
    mixed.order_by_expr_with_nulls(dist.clone(), Order::Asc, NullOrdering::Last);
    assert_eq!(
        validate_no_score_and_vector(&mixed),
        Err(ValidationError::ScoreAndVectorOrderUnsupported)
    );
    assert_eq!(
        validate_select_limit(&mixed),
        Err(ValidationError::ScoreAndVectorOrderUnsupported)
    );

    // DESC and NULLS FIRST rejected
    let mut desc_sel = Query::select();
    desc_sel
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .order_by_expr_with_nulls(dist.clone(), Order::Desc, NullOrdering::Last)
        .limit(5);
    assert!(matches!(
        validate_select_vector_order(&desc_sel),
        Err(ValidationError::InvalidVectorOrder(_))
    ));

    let mut nf_sel = Query::select();
    nf_sel
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .order_by_expr_with_nulls(dist.clone(), Order::Asc, NullOrdering::First)
        .limit(5);
    assert!(matches!(
        validate_select_vector_order(&nf_sel),
        Err(ValidationError::InvalidVectorOrder(_))
    ));

    // > 4 tiebreakers rejected
    let mut too_many = Query::select();
    too_many
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .limit(5);
    let err = vector::order_by_distance(
        &mut too_many,
        dist,
        [
            Alias::new("a"),
            Alias::new("b"),
            Alias::new("c"),
            Alias::new("d"),
            Alias::new("e"),
        ],
        5,
    )
    .unwrap_err();
    assert_eq!(
        err,
        ValidationError::TooManyVectorTiebreakers {
            count: 5,
            max: MAX_VECTOR_TIEBREAKERS,
        }
    );

    // Field Top-K max 3 columns
    assert!(validate_field_top_k_keys(MAX_FIELD_TOP_K_KEYS).is_ok());
    assert_eq!(
        validate_field_top_k_keys(4),
        Err(ValidationError::TooManyTopKOrderKeys { count: 4, max: 3 })
    );
}

#[test]
fn hybrid_rrf_cte_builds_expected_sql_and_validates() {
    let (sql, values) = hybrid::rrf()
        .from(Alias::new("mock_items"))
        .key(Alias::new("id"))
        .column(Alias::new("description"))
        .shared_filter(Expr::col(Alias::new("in_stock")).eq(true))
        .k(DEFAULT_RRF_K)
        .text(
            RrfBranch::bm25()
                .match_any(Alias::new("description"), "running shoes")
                .tiebreak(Alias::new("id"))
                .limit(100)
                .weight(1.0),
        )
        .vector(
            RrfBranch::cosine(Alias::new("embedding"), vec![0.1_f32, 0.2, 0.3])
                .tiebreak(Alias::new("id"))
                .limit(100)
                .weight(0.7),
        )
        .limit(10)
        .build_sql()
        .unwrap();

    assert!(sql.contains("WITH \"text\" AS"), "sql={sql}");
    assert!(sql.contains("\"vector\" AS"), "sql={sql}");
    assert!(sql.contains("\"fused\" AS"), "sql={sql}");
    assert!(
        sql.contains("RANK() OVER (ORDER BY pdb.score(\"id\") DESC, \"id\" ASC)"),
        "sql={sql}"
    );
    assert!(sql.contains("ASC NULLS LAST"), "sql={sql}");
    assert!(
        sql.contains("@@@ pdb.all()"),
        "vector branch auto-adds pdb.all(): {sql}"
    );
    assert!(
        sql.contains("1.0 / (60 + \"rank\")"),
        "RRF weight 1.0 must emit numeric literal 1.0, not integer 1: {sql}"
    );
    assert!(
        !sql.contains(" 1 / (60 + \"rank\")") && !sql.contains("SELECT \"id\", 1 /"),
        "RRF must never emit integer division 1 / (k + rank): {sql}"
    );
    assert!(sql.contains("0.7 / (60 + \"rank\")"), "sql={sql}");
    assert!(sql.contains("UNION ALL"), "sql={sql}");
    assert!(
        sql.contains("SUM(\"weight\")::float8 AS \"score\""),
        "sql={sql}"
    );
    assert!(!values.0.is_empty());

    // Validation errors
    let k0 = hybrid::rrf().k(0).build();
    assert!(matches!(k0, Err(ValidationError::InvalidRrfConfig(_))));

    let no_pred = hybrid::rrf()
        .from(Alias::new("mock_items"))
        .key(Alias::new("id"))
        .text(RrfBranch::bm25().limit(10))
        .vector(RrfBranch::l2(Alias::new("embedding"), [1.0_f32]).limit(10))
        .limit(5)
        .build();
    assert!(matches!(no_pred, Err(ValidationError::InvalidRrfConfig(_))));
}

#[test]
fn join_pushdown_helpers_and_validations() {
    let sum = join::score_sum(
        (Alias::new("items"), Alias::new("id")),
        (Alias::new("brands"), Alias::new("id")),
    );
    let weighted = join::score_weighted((Alias::new("items"), Alias::new("id")), 2.5).unwrap();
    let multi = join::score_sum_weighted(&[
        (
            (Alias::new("items"), Alias::new("id")).into_column_ref(),
            1.0,
        ),
        (
            (Alias::new("brands"), Alias::new("id")).into_column_ref(),
            0.5,
        ),
    ])
    .unwrap();
    let outer = join::outer_score_sum(
        (Alias::new("items"), Alias::new("id")),
        (Alias::new("brands"), Alias::new("id")),
    );

    let mut select = Query::select();
    select
        .expr_as(sum, Alias::new("s1"))
        .expr_as(weighted, Alias::new("s2"))
        .expr_as(multi, Alias::new("s3"))
        .expr_as(outer, Alias::new("s4"))
        .from(Alias::new("items"))
        .left_join(
            Alias::new("brands"),
            Expr::col((Alias::new("items"), Alias::new("brand_id")))
                .equals((Alias::new("brands"), Alias::new("id"))),
        );

    // Missing ParadeDB predicate is rejected before LIMIT
    assert_eq!(
        join::require_limit(&select),
        Err(ValidationError::MissingParadeDbPredicate {
            context: "ParadeDB join pushdown",
        })
    );
    select.and_where(
        Expr::col((Alias::new("items"), Alias::new("description"))).pdb_match_any("shoes"),
    );
    assert_eq!(
        join::require_limit(&select),
        Err(ValidationError::MissingJoinLimit)
    );
    select.limit(10);
    assert!(join::require_limit(&select).is_ok());

    let (sql, _) = select.build(PostgresQueryBuilder);
    assert!(
        sql.contains("COALESCE(pdb.score(\"items\".\"id\"), 0)"),
        "sql={sql}"
    );
    assert!(
        sql.contains("(2.5 * pdb.score(\"items\".\"id\"))"),
        "sql={sql}"
    );

    // Negative weight rejected
    assert!(matches!(
        join::score_weighted(Alias::new("id"), -1.0),
        Err(ValidationError::InvalidJoinConfig(_))
    ));

    // JoinPushdown descriptor validations
    let valid_jp = JoinPushdown::new()
        .table("items")
        .table("brands")
        .join_type(JoinType::Left)
        .join_key("items", "brand_id", "brands", "id")
        .score_order(JoinScoreOrder {
            terms: vec![
                ("items".into(), "id".into(), 1.0),
                ("brands".into(), "id".into(), 0.5),
            ],
            outer_coalesce: true,
        })
        .limit(10);
    assert!(valid_jp.validate_select(&select).is_ok());

    // Vector join tiebreaker from wrong table rejected
    let bad_vec_jp = JoinPushdown::new()
        .table("items")
        .table("brands")
        .join_key("items", "brand_id", "brands", "id")
        .vector_order(JoinVectorOrder {
            table: "items".into(),
            column: "embedding".into(),
            metric: VectorMetric::Cosine,
            tiebreakers: vec![("brands".into(), "id".into())],
        })
        .limit(10);
    assert_eq!(
        bad_vec_jp.validate(),
        Err(ValidationError::JoinVectorTiebreakTableMismatch {
            vector_table: "items".into(),
            tiebreak_table: "brands".into(),
        })
    );

    // Aggregate join allowed without LIMIT (still requires join keys)
    let agg_jp = JoinPushdown::new()
        .table("items")
        .table("brands")
        .join_key("items", "brand_id", "brands", "id")
        .aggregate_only(true);
    assert!(agg_jp.validate().is_ok());

    // JoinPushdown::validate_select rejects queries without a real JOIN
    let mut no_join = Query::select();
    no_join
        .column(Alias::new("id"))
        .from(Alias::new("items"))
        .and_where(Expr::col(Alias::new("description")).pdb_match_any("shoes"))
        .limit(10);
    assert!(matches!(
        valid_jp.validate_select(&no_join),
        Err(ValidationError::InvalidJoinConfig(_))
    ));

    // JoinPushdown::validate_select rejects missing ParadeDB predicate
    let mut no_pred_join = Query::select();
    no_pred_join
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .inner_join(
            Alias::new("brands"),
            Expr::col((Alias::new("items"), Alias::new("brand_id")))
                .equals((Alias::new("brands"), Alias::new("id"))),
        )
        .limit(10);
    assert_eq!(
        valid_jp.validate_select(&no_pred_join),
        Err(ValidationError::MissingParadeDbPredicate {
            context: "ParadeDB join pushdown",
        })
    );

    // JoinPushdown without join_key is rejected
    let no_keys_jp = JoinPushdown::new().table("items").table("brands").limit(10);
    assert!(matches!(
        no_keys_jp.validate(),
        Err(ValidationError::InvalidJoinConfig(_))
    ));
}

#[test]
fn where_vector_distance_and_empty_tiebreakers_are_rejected() {
    let dist = Expr::col(Alias::new("embedding"))
        .try_cosine_distance(vec![1.0_f32, 2.0])
        .unwrap();
    let mut bad_where = Query::select();
    bad_where
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(dist.clone().lt(0.5))
        .order_by_expr_with_nulls(dist.clone(), Order::Asc, NullOrdering::Last)
        .limit(10);

    assert!(vector::select_has_where_vector_distance(&bad_where));
    assert_eq!(
        vector::validate_no_where_vector_distance(&bad_where),
        Err(ValidationError::WhereVectorDistanceUnsupported)
    );
    assert_eq!(
        validate_select_vector_order(&bad_where),
        Err(ValidationError::WhereVectorDistanceUnsupported)
    );
    assert_eq!(
        validate_select_limit(&bad_where),
        Err(ValidationError::WhereVectorDistanceUnsupported)
    );

    // Empty tiebreakers rejected on vector::order_by_distance
    let mut no_tb = Query::select();
    no_tb
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"));
    assert!(matches!(
        vector::order_by_distance(&mut no_tb, dist.clone(), std::iter::empty::<Alias>(), 5),
        Err(ValidationError::InvalidVectorOrder(_))
    ));
}

#[test]
fn try_distance_helpers_and_pgvector_wrappers() {
    let pgv = Expr::col(Alias::new("embedding"))
        .try_cosine_distance(vector::PgVector(vec![0.1_f32, 0.2]))
        .unwrap();
    let pdbv = Expr::col(Alias::new("embedding"))
        .try_l2_distance(vector::ParadeDbVector(vec![0.1_f32, 0.2]))
        .unwrap();
    let (sql, _) = Query::select()
        .expr_as(pgv, Alias::new("pgv"))
        .expr_as(pdbv, Alias::new("pdbv"))
        .from(Alias::new("mock_items"))
        .build(PostgresQueryBuilder);
    assert!(
        sql.contains("::vector"),
        "PgVector must cast to ::vector: {sql}"
    );
    assert!(
        sql.contains("::pdb.vector"),
        "ParadeDbVector must cast to ::pdb.vector: {sql}"
    );

    // Fallible try_* rejects empty, NaN, +Inf, -Inf
    assert!(matches!(
        Expr::col(Alias::new("e")).try_cosine_distance(Vec::<f32>::new()),
        Err(ValidationError::InvalidVector(_))
    ));
    assert!(matches!(
        Expr::col(Alias::new("e")).try_cosine_distance(vec![f32::NAN]),
        Err(ValidationError::InvalidVector(_))
    ));
    assert!(matches!(
        Expr::col(Alias::new("e")).try_l2_distance(vec![f32::INFINITY]),
        Err(ValidationError::InvalidVector(_))
    ));
    assert!(matches!(
        Expr::col(Alias::new("e")).try_inner_product(vec![f32::NEG_INFINITY]),
        Err(ValidationError::InvalidVector(_))
    ));
}

#[test]
#[should_panic(expected = "invalid ParadeDB vector")]
fn cosine_distance_panics_on_nan() {
    let _ = Expr::col(Alias::new("e")).cosine_distance(vec![f32::NAN]);
}

#[test]
#[should_panic(expected = "invalid ParadeDB vector")]
fn cosine_distance_panics_on_empty() {
    let _ = Expr::col(Alias::new("e")).cosine_distance(Vec::<f32>::new());
}

#[test]
fn vector_order_validation_requires_explicit_nulls_last() {
    let dist = Expr::col(Alias::new("embedding"))
        .try_cosine_distance(vec![0.1_f32, 0.2, 0.3])
        .unwrap();

    // Explicit ASC NULLS LAST passes
    let mut valid = Query::select();
    valid
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .order_by_expr_with_nulls(dist.clone(), Order::Asc, NullOrdering::Last)
        .limit(5);
    assert!(validate_select_vector_order(&valid).is_ok());

    // Hand-written ORDER BY distance ASC (missing NULLS LAST) is rejected
    let mut missing_nulls = Query::select();
    missing_nulls
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .order_by_expr(dist.clone(), Order::Asc)
        .limit(5);
    assert!(matches!(
        validate_select_vector_order(&missing_nulls),
        Err(ValidationError::InvalidVectorOrder(_))
    ));

    // ORDER BY distance ASC with tiebreaker but missing NULLS LAST is also rejected
    let mut missing_nulls_tb = Query::select();
    missing_nulls_tb
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .order_by_expr(dist, Order::Asc)
        .order_by(Alias::new("id"), Order::Asc)
        .limit(5);
    assert!(matches!(
        validate_select_vector_order(&missing_nulls_tb),
        Err(ValidationError::InvalidVectorOrder(_))
    ));
}

#[test]
fn join_validation_accepts_vector_order_on_inner_join_and_rejects_outer_join() {
    let dist = Expr::col((Alias::new("items"), Alias::new("embedding")))
        .try_cosine_distance(vec![0.1_f32, 0.2, 0.3])
        .unwrap();

    // INNER JOIN with vector distance ORDER BY ASC NULLS LAST and no lexical predicate passes (0.28.3)
    let mut vec_inner = Query::select();
    vec_inner
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .inner_join(
            Alias::new("brands"),
            Expr::col((Alias::new("items"), Alias::new("brand_id")))
                .equals((Alias::new("brands"), Alias::new("id"))),
        )
        .order_by_expr_with_nulls(dist.clone(), Order::Asc, NullOrdering::Last)
        .order_by((Alias::new("items"), Alias::new("id")), Order::Asc)
        .limit(10);
    assert!(join::require_limit(&vec_inner).is_ok());

    let jp = JoinPushdown::new()
        .table("items")
        .table("brands")
        .join_type(JoinType::Inner)
        .join_key("items", "brand_id", "brands", "id")
        .vector_order(JoinVectorOrder {
            table: "items".into(),
            column: "embedding".into(),
            metric: VectorMetric::Cosine,
            tiebreakers: vec![("items".into(), "id".into())],
        })
        .limit(10);
    assert!(jp.validate_select(&vec_inner).is_ok());

    // LEFT JOIN with vector-only ORDER BY is rejected
    let mut vec_left = Query::select();
    vec_left
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .left_join(
            Alias::new("brands"),
            Expr::col((Alias::new("items"), Alias::new("brand_id")))
                .equals((Alias::new("brands"), Alias::new("id"))),
        )
        .order_by_expr_with_nulls(dist.clone(), Order::Asc, NullOrdering::Last)
        .limit(10);
    assert!(matches!(
        join::require_limit(&vec_left),
        Err(ValidationError::InvalidJoinConfig(_))
    ));

    let jp_left = JoinPushdown::new()
        .table("items")
        .table("brands")
        .join_type(JoinType::Left)
        .join_key("items", "brand_id", "brands", "id")
        .vector_order(JoinVectorOrder {
            table: "items".into(),
            column: "embedding".into(),
            metric: VectorMetric::Cosine,
            tiebreakers: vec![("items".into(), "id".into())],
        })
        .limit(10);
    assert!(matches!(
        jp_left.validate_select(&vec_left),
        Err(ValidationError::InvalidJoinConfig(_))
    ));

    // INNER JOIN with vector ORDER BY missing NULLS LAST is rejected
    let mut vec_missing_nulls = Query::select();
    vec_missing_nulls
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .inner_join(
            Alias::new("brands"),
            Expr::col((Alias::new("items"), Alias::new("brand_id")))
                .equals((Alias::new("brands"), Alias::new("id"))),
        )
        .order_by_expr(dist, Order::Asc)
        .limit(10);
    assert!(matches!(
        join::require_limit(&vec_missing_nulls),
        Err(ValidationError::InvalidVectorOrder(_))
    ));
}

#[test]
fn vector_order_by_distance_requires_nonzero_limit() {
    let dist = vector::cosine_distance(Alias::new("embedding"), vec![0.1_f32, 0.2]).unwrap();
    let mut sel = Query::select();
    sel.column(Alias::new("id")).from(Alias::new("mock_items"));
    let err = vector::order_by_distance(&mut sel, dist.clone(), [Alias::new("id")], 0).unwrap_err();
    assert_eq!(err, ValidationError::MissingVectorLimit);

    vector::order_by_distance(&mut sel, dist, [Alias::new("id")], 7).unwrap();
    let (sql, vals) = sel.build(PostgresQueryBuilder);
    assert!(sql.contains("ASC NULLS LAST"), "sql={sql}");
    assert!(sql.contains("LIMIT $2"), "sql={sql}");
    assert_eq!(vals.0.len(), 2);
}

#[test]
fn hybrid_rrf_binds_query_vector_once_and_reuses_placeholder() {
    // 1. Standard BM25 + Vector branch:
    //    text branch binds $1 (query), $2 (limit)
    //    vector branch MUST bind $3::pdb.vector ONCE and reuse $3::pdb.vector in both RANK() and ORDER BY,
    //    followed by $4 (vector branch limit), $5 (final limit).
    let (sql, values) = hybrid::rrf()
        .from(Alias::new("mock_items"))
        .key(Alias::new("id"))
        .column(Alias::new("description"))
        .k(60)
        .text(
            RrfBranch::bm25()
                .match_any(Alias::new("description"), "running shoes")
                .tiebreak(Alias::new("id"))
                .limit(100)
                .weight(1.0),
        )
        .vector(
            RrfBranch::cosine(Alias::new("embedding"), vec![0.1_f32, 0.2, 0.3])
                .tiebreak(Alias::new("id"))
                .limit(100)
                .weight(0.7),
        )
        .limit(10)
        .build_sql()
        .unwrap();

    assert_eq!(
        sql.matches("$3::pdb.vector").count(),
        2,
        "vector placeholder $3::pdb.vector must be reused in both RANK() and ORDER BY: {sql}"
    );
    assert!(
        !sql.contains("$4::pdb.vector"),
        "vector must NOT be bound a second time as $4::pdb.vector: {sql}"
    );
    assert_eq!(
        values.0.len(),
        5,
        "expected exactly 5 bound params, got {values:?}"
    );
    assert_eq!(
        format!("{:?}", values.0[2]),
        r#"String(Some("[0.1,0.2,0.3]"))"#,
        "3rd bound param ($3) must be the query vector"
    );
    let vec_occurrences = values
        .0
        .iter()
        .filter(|v| format!("{v:?}").contains("[0.1,0.2,0.3]"))
        .count();
    assert_eq!(
        vec_occurrences, 1,
        "query vector must appear only once in Values: {values:?}"
    );

    // 2. With shared_filter (binds parameter in WHERE of BOTH branches):
    //    text branch: $1 (in_stock), $2 (match_any), $3 (limit)
    //    vector branch: SELECT RANK() binds $4::pdb.vector FIRST, WHERE binds $5 (in_stock),
    //                   ORDER BY reuses $4::pdb.vector, LIMIT binds $6; final LIMIT binds $7.
    let (sql_sf, vals_sf) = hybrid::rrf()
        .from(Alias::new("mock_items"))
        .key(Alias::new("id"))
        .column(Alias::new("description"))
        .shared_filter(Expr::col(Alias::new("in_stock")).eq(true))
        .text(
            RrfBranch::bm25()
                .match_any(Alias::new("description"), "running shoes")
                .tiebreak(Alias::new("id"))
                .limit(50)
                .weight(1.0),
        )
        .vector(
            RrfBranch::cosine(Alias::new("embedding"), vec![1.0_f32, 0.5])
                .tiebreak(Alias::new("id"))
                .limit(50)
                .weight(0.7),
        )
        .limit(10)
        .build_sql()
        .unwrap();

    assert_eq!(
        sql_sf.matches("$4::pdb.vector").count(),
        2,
        "with shared_filter, vector placeholder $4::pdb.vector must be reused twice: {sql_sf}"
    );
    assert_eq!(vals_sf.0.len(), 7, "vals_sf={vals_sf:?}, sql={sql_sf}");
    assert_eq!(
        format!("{:?}", vals_sf.0[3]),
        r#"String(Some("[1,0.5]"))"#,
        "$4 must be the query vector"
    );

    // 3. Vector branch FIRST, BM25 branch SECOND + PgVector RHS (::vector):
    //    vector branch: $1::vector in both RANK() and ORDER BY, $2 (limit)
    //    text branch: $3 (match_any), $4 (limit)
    //    final limit: $5
    let (sql_vf, vals_vf) = hybrid::rrf()
        .from(Alias::new("mock_items"))
        .key(Alias::new("id"))
        .branch(
            "vec_first",
            RrfBranch::vector(
                Alias::new("embedding"),
                VectorMetric::L2,
                vector::PgVector(vec![0.25_f32, 0.75]),
            )
            .tiebreak(Alias::new("id"))
            .limit(20)
            .weight(0.8),
        )
        .branch(
            "bm25_second",
            RrfBranch::bm25()
                .match_any(Alias::new("description"), "shoes")
                .tiebreak(Alias::new("id"))
                .limit(20)
                .weight(1.0),
        )
        .limit(5)
        .build_sql()
        .unwrap();

    assert_eq!(
        sql_vf.matches("$1::vector").count(),
        2,
        "vector-first PgVector branch must reuse $1::vector twice: {sql_vf}"
    );
    assert_eq!(vals_vf.0.len(), 5, "vals_vf={vals_vf:?}");
    assert_eq!(
        format!("{:?}", vals_vf.0[0]),
        r#"String(Some("[0.25,0.75]"))"#,
        "$1 must be the PgVector query"
    );

    // 4. Two vector branches + one BM25 branch: each vector branch binds once and reuses its own $N
    let (sql_two_vec, vals_two_vec) = hybrid::rrf()
        .from(Alias::new("mock_items"))
        .key(Alias::new("id"))
        .text(
            RrfBranch::bm25()
                .match_any(Alias::new("description"), "shoes")
                .limit(25),
        )
        .branch(
            "vec_title",
            RrfBranch::cosine(Alias::new("title_emb"), vec![1.0_f32, 0.0]).limit(25),
        )
        .branch(
            "vec_body",
            RrfBranch::cosine(Alias::new("body_emb"), vec![0.0_f32, 1.0]).limit(25),
        )
        .limit(5)
        .build_sql()
        .unwrap();

    assert_eq!(
        sql_two_vec.matches("$3::pdb.vector").count(),
        2,
        "first vector branch must reuse $3::pdb.vector: {sql_two_vec}"
    );
    assert_eq!(
        sql_two_vec.matches("$5::pdb.vector").count(),
        2,
        "second vector branch must reuse $5::pdb.vector: {sql_two_vec}"
    );
    assert_eq!(vals_two_vec.0.len(), 7, "vals_two_vec={vals_two_vec:?}");
    assert_eq!(
        format!("{:?}", vals_two_vec.0[2]),
        r#"String(Some("[1,0]"))"#
    );
    assert_eq!(
        format!("{:?}", vals_two_vec.0[4]),
        r#"String(Some("[0,1]"))"#
    );
}

#[test]
fn join_validators_support_paradedb_semi_and_anti_shapes() {
    // 1. SEMI join via IN (SELECT ...)
    let mut sub_in = Query::select();
    sub_in
        .column(Alias::new("id"))
        .from(Alias::new("brands"))
        .and_where(Expr::col(Alias::new("name")).pdb_match_any("acme"));

    let mut semi_in_q = Query::select();
    semi_in_q
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .and_where(
            Expr::col((Alias::new("items"), Alias::new("description"))).pdb_match_any("shoes"),
        )
        .and_where(join::semi_in(
            (Alias::new("items"), Alias::new("brand_id")),
            sub_in,
        ))
        .limit(10);

    assert!(join::select_has_join(&semi_in_q));
    assert!(join::select_has_semi_join(&semi_in_q));
    assert!(!join::select_has_anti_join(&semi_in_q));
    join::require_limit(&semi_in_q).unwrap();

    let semi_desc = JoinPushdown::new()
        .table("items")
        .table("brands")
        .join_type(JoinType::Semi)
        .join_key("items", "brand_id", "brands", "id")
        .limit(10);
    semi_desc.validate_select(&semi_in_q).unwrap();

    // 2. SEMI join via EXISTS (SELECT ...)
    let mut sub_exists = Query::select();
    sub_exists
        .expr(Expr::val(1))
        .from(Alias::new("brands"))
        .and_where(
            Expr::col((Alias::new("brands"), Alias::new("id")))
                .equals((Alias::new("items"), Alias::new("brand_id"))),
        )
        .and_where(Expr::col((Alias::new("brands"), Alias::new("name"))).pdb_match_any("acme"));

    let mut semi_exists_q = Query::select();
    semi_exists_q
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .and_where(
            Expr::col((Alias::new("items"), Alias::new("description"))).pdb_match_any("shoes"),
        )
        .and_where(join::semi_exists(sub_exists))
        .limit(10);

    assert!(join::select_has_semi_join(&semi_exists_q));
    assert!(!join::select_has_anti_join(&semi_exists_q));
    join::require_limit(&semi_exists_q).unwrap();
    semi_desc.validate_select(&semi_exists_q).unwrap();

    // 3. SEMI join with vector distance ORDER BY (allowed in ParadeDB 0.28.3)
    let mut sub_vec = Query::select();
    sub_vec
        .column(Alias::new("id"))
        .from(Alias::new("brands"))
        .and_where(Expr::col(Alias::new("name")).pdb_match_any("acme"));
    let dist = vector::cosine_distance(
        (Alias::new("items"), Alias::new("embedding")),
        vec![1.0_f32, 0.0],
    )
    .unwrap();
    let mut semi_vec_q = Query::select();
    semi_vec_q
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .and_where(join::semi_in(
            (Alias::new("items"), Alias::new("brand_id")),
            sub_vec,
        ));
    vector::order_by_distance(
        &mut semi_vec_q,
        dist.clone(),
        [(Alias::new("items"), Alias::new("id"))],
        10,
    )
    .unwrap();
    join::require_limit(&semi_vec_q).unwrap();
    semi_desc.validate_select(&semi_vec_q).unwrap();

    // 4. ANTI join via NOT EXISTS (SELECT ...) and NOT IN (SELECT ...)
    let mut sub_anti = Query::select();
    sub_anti
        .expr(Expr::val(1))
        .from(Alias::new("brands"))
        .and_where(
            Expr::col((Alias::new("brands"), Alias::new("id")))
                .equals((Alias::new("items"), Alias::new("brand_id"))),
        )
        .and_where(Expr::col((Alias::new("brands"), Alias::new("name"))).pdb_match_any("blocked"));

    let mut anti_q = Query::select();
    anti_q
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .and_where(
            Expr::col((Alias::new("items"), Alias::new("description"))).pdb_match_any("shoes"),
        )
        .and_where(join::anti_not_exists(sub_anti))
        .limit(10);

    assert!(join::select_has_join(&anti_q));
    assert!(join::select_has_anti_join(&anti_q));
    assert!(!join::select_has_semi_join(&anti_q));
    join::require_limit(&anti_q).unwrap();

    let anti_desc = JoinPushdown::new()
        .table("items")
        .table("brands")
        .join_type(JoinType::Anti)
        .join_key("items", "brand_id", "brands", "id")
        .limit(10);
    anti_desc.validate_select(&anti_q).unwrap();

    // Mismatched JoinType::Semi on an ANTI query is rejected
    assert!(matches!(
        semi_desc.validate_select(&anti_q),
        Err(ValidationError::InvalidJoinConfig(_))
    ));
    // Mismatched JoinType::Anti on a SEMI query is rejected
    assert!(matches!(
        anti_desc.validate_select(&semi_in_q),
        Err(ValidationError::InvalidJoinConfig(_))
    ));

    // Vector distance ORDER BY on ANTI join is rejected
    let mut sub_anti_vec = Query::select();
    sub_anti_vec
        .column(Alias::new("id"))
        .from(Alias::new("brands"))
        .and_where(Expr::col(Alias::new("name")).pdb_match_any("blocked"));
    let mut anti_vec_q = Query::select();
    anti_vec_q
        .column((Alias::new("items"), Alias::new("id")))
        .from(Alias::new("items"))
        .and_where(join::anti_not_in(
            (Alias::new("items"), Alias::new("brand_id")),
            sub_anti_vec,
        ));
    vector::order_by_distance(
        &mut anti_vec_q,
        dist,
        [(Alias::new("items"), Alias::new("id"))],
        10,
    )
    .unwrap();
    assert!(matches!(
        join::require_limit(&anti_vec_q),
        Err(ValidationError::InvalidJoinConfig(_))
    ));
}

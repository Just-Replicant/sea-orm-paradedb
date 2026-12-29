#![cfg(feature = "sea-query-1")]

//! Phase 5 (0.2.0) full `api.json5` parity audit: verifies 100% coverage of all 10 operators,
//! 29 `pdb.*` functions, and 19 types with zero deferred symbols.

use std::collections::BTreeMap;

use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
use sea_query_paradedb::agg::{self, Agg, AggregateVisibility, FN_AGG, FN_COMBINE_AGG};
use sea_query_paradedb::expr::ParadeDbExpr;
use sea_query_paradedb::vector::{OP_COSINE_DISTANCE, OP_INNER_PRODUCT, OP_L2_DISTANCE};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct ApiManifest {
    operators: BTreeMap<String, String>,
    functions: BTreeMap<String, String>,
    types: BTreeMap<String, String>,
}

#[test]
fn api_json5_has_zero_deferred_symbols_in_phase5() {
    let manifest: ApiManifest =
        json5::from_str(include_str!("../api.json5")).expect("valid api.json5");

    // Verify all 3 Phase 5 vector operators match api.json5 and render SQL
    assert_eq!(
        manifest.operators.get("OP_L2_DISTANCE").map(String::as_str),
        Some(OP_L2_DISTANCE)
    );
    assert_eq!(
        manifest
            .operators
            .get("OP_COSINE_DISTANCE")
            .map(String::as_str),
        Some(OP_COSINE_DISTANCE)
    );
    assert_eq!(
        manifest
            .operators
            .get("OP_INNER_PRODUCT")
            .map(String::as_str),
        Some(OP_INNER_PRODUCT)
    );

    let (vec_sql, _) = Query::select()
        .expr(Expr::col(Alias::new("e")).l2_distance([1.0_f32]))
        .expr(Expr::col(Alias::new("e")).cosine_distance([1.0_f32]))
        .expr(Expr::col(Alias::new("e")).inner_product([1.0_f32]))
        .from(Alias::new("mock_items"))
        .build(PostgresQueryBuilder);
    assert!(vec_sql.contains(OP_L2_DISTANCE));
    assert!(vec_sql.contains(OP_COSINE_DISTANCE));
    assert!(vec_sql.contains(OP_INNER_PRODUCT));

    // Verify both Phase 5 aggregate functions match api.json5 and render SQL
    assert_eq!(
        manifest.functions.get("FN_AGG").map(String::as_str),
        Some(FN_AGG)
    );
    assert_eq!(
        manifest.functions.get("FN_COMBINE_AGG").map(String::as_str),
        Some(FN_COMBINE_AGG)
    );

    let (agg_sql, _) = Query::select()
        .expr(agg::agg(Agg::filter_all(), AggregateVisibility::Transaction).over())
        .expr(
            agg::combine_agg(agg::agg(
                Agg::value_count("id"),
                AggregateVisibility::Transaction,
            ))
            .unwrap()
            .over(),
        )
        .from(Alias::new("mock_items"))
        .build(PostgresQueryBuilder);
    assert!(agg_sql.contains(FN_AGG));
    assert!(agg_sql.contains(FN_COMBINE_AGG));

    // Verify every single operator, function, and type in api.json5 has snapshot/example coverage
    let corpus = [
        include_str!("phase1_snapshots.rs"),
        include_str!("phase2_snapshots.rs"),
        include_str!("phase3_snapshots.rs"),
        include_str!("phase5_snapshots.rs"),
        include_str!("v030_snapshots.rs"),
        include_str!("readme_quickstart.rs"),
        include_str!("../examples/create_index.rs"),
    ]
    .join("\n");

    assert_eq!(manifest.operators.len(), 10);
    assert_eq!(manifest.functions.len(), 29);
    assert_eq!(manifest.types.len(), 20);

    for (k, op) in &manifest.operators {
        assert!(
            corpus.contains(op.as_str()),
            "operator {k} ({op}) missing from test corpus"
        );
    }
    for (k, f) in &manifest.functions {
        let present = corpus.contains(f.as_str())
            || (k == "FN_AGG" && corpus.contains("FN_AGG"))
            || (k == "FN_COMBINE_AGG" && corpus.contains("FN_COMBINE_AGG"));
        assert!(present, "function {k} ({f}) missing from test corpus");
    }
    for (k, ty) in &manifest.types {
        let present = corpus.contains(ty.as_str())
            || (ty == "pdb.query" && corpus.contains("PDB_TYPE_QUERY"));
        assert!(present, "type {k} ({ty}) missing from test corpus");
    }
}

#[test]
fn v030_gucs_and_json_dynamic_parity() {
    use sea_query_paradedb::guc::ParadeDbGuc;
    use sea_query_paradedb::json::PDB_TYPE_JSON_DYNAMIC;
    use std::collections::BTreeSet;

    assert_eq!(PDB_TYPE_JSON_DYNAMIC, "pdb.json_dynamic");
    assert_eq!(ParadeDbGuc::ALL.len(), 59);
    let unique: BTreeSet<&str> = ParadeDbGuc::ALL.iter().map(|g| g.name()).collect();
    assert_eq!(unique.len(), 59, "all 59 GUCs must have unique names");
    for name in unique {
        assert!(
            name.starts_with("paradedb.") || name.starts_with("pdb."),
            "unexpected GUC prefix: {name}"
        );
    }
}

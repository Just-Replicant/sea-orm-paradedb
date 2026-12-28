use sea_orm_paradedb::diagnostics::ExplainPlan;

#[test]
fn explain_plan_detects_paradedb_base_scan_top_k_and_scores() {
    let plan = ExplainPlan {
        lines: vec![
            "Limit  (cost=1.20..2.40 rows=5 width=44)".to_string(),
            "  ->  Custom Scan (ParadeDB Base Scan) on mock_items  (cost=1.20..2.40 rows=5 width=44)".to_string(),
            "        Index: search_idx".to_string(),
            "        Exec Method: TopKScanExecState".to_string(),
            "        Scores: true".to_string(),
        ],
    };

    assert!(plan.uses_paradedb_scan());
    assert!(plan.uses_paradedb_base_scan());
    assert!(!plan.uses_paradedb_join_scan());
    assert!(!plan.uses_seq_scan());
    assert!(plan.uses_top_k());
    assert!(plan.scores_enabled());
    assert!(plan.assert_paradedb_pushdown().is_ok());
    assert!(plan.assert_top_k_pushdown().is_ok());
    assert!(plan.assert_scores_enabled().is_ok());
}

#[test]
fn explain_plan_detects_join_scan() {
    let plan = ExplainPlan {
        lines: vec![
            "Custom Scan (ParadeDB Join Scan) on mock_items".to_string(),
            "  Scores: true".to_string(),
        ],
    };

    assert!(plan.uses_paradedb_scan());
    assert!(!plan.uses_paradedb_base_scan());
    assert!(plan.uses_paradedb_join_scan());
    assert!(plan.assert_paradedb_pushdown().is_ok());
    assert!(plan.assert_scores_enabled().is_ok());
}

#[test]
fn explain_plan_rejects_seq_scan_fallback_and_partial_index_mismatch() {
    let seq_plan = ExplainPlan {
        lines: vec![
            "Seq Scan on partial_items  (cost=0.00..15.20 rows=3 width=36)".to_string(),
            "  Filter: (description ||| 'running shoes'::text)".to_string(),
        ],
    };

    assert!(!seq_plan.uses_paradedb_scan());
    assert!(seq_plan.uses_seq_scan());
    let err = seq_plan.assert_paradedb_pushdown().unwrap_err();
    assert!(err.contains("Seq Scan"), "unexpected error: {err}");
    assert!(seq_plan.assert_top_k_pushdown().is_err());
    assert!(seq_plan.assert_scores_enabled().is_err());
}

#[test]
fn explain_plan_rejects_non_paradedb_custom_scan() {
    let other_custom_scan = ExplainPlan {
        lines: vec!["Custom Scan (SomeOtherExtension) on mock_items".to_string()],
    };

    assert!(!other_custom_scan.uses_paradedb_scan());
    assert!(!other_custom_scan.uses_paradedb_base_scan());
    assert!(other_custom_scan.assert_paradedb_pushdown().is_err());
}

#[test]
fn explain_plan_detects_missing_top_k_or_scores() {
    let base_only = ExplainPlan {
        lines: vec![
            "Custom Scan (ParadeDB Base Scan) on mock_items".to_string(),
            "  Scores: false".to_string(),
        ],
    };

    assert!(base_only.assert_paradedb_pushdown().is_ok());
    assert!(base_only.assert_top_k_pushdown().is_err());
    assert!(base_only.assert_scores_enabled().is_err());
}

#[test]
fn explain_plan_detects_json_format_scores() {
    let json_plan = ExplainPlan {
        lines: vec![
            r#"[{"Plan":{"Node Type":"Custom Scan","Custom Plan Provider":"ParadeDB Base Scan","Scores": true}}]"#.to_string(),
        ],
    };

    assert!(json_plan.uses_paradedb_scan());
    assert!(json_plan.uses_paradedb_base_scan());
    assert!(json_plan.scores_enabled());
    assert!(json_plan.assert_paradedb_pushdown().is_ok());
    assert!(json_plan.assert_scores_enabled().is_ok());
}

#[test]
fn explain_plan_detects_json_seq_scan_and_top_k() {
    let seq_json = ExplainPlan {
        lines: vec![
            r#"[{"Plan":{"Node Type":"Seq Scan","Relation Name":"mock_items"}}]"#.to_string(),
        ],
    };
    assert!(seq_json.uses_seq_scan());
    assert!(seq_json.assert_paradedb_pushdown().is_err());

    let topk_json = ExplainPlan {
        lines: vec![
            r#"[{"Plan":{"Node Type":"Custom Scan","Custom Plan Provider":"ParadeDB Base Scan","Exec Method":"TopKScanExecState","Scores":true}}]"#
                .to_string(),
        ],
    };
    assert!(topk_json.uses_top_k());
    assert!(topk_json.assert_top_k_pushdown().is_ok());
}

#[test]
fn explain_plan_does_not_treat_index_scan_as_seq_scan() {
    let plan = ExplainPlan {
        lines: vec![
            "Index Scan using mock_items_pkey on mock_items".to_string(),
            "  Filter: (description ||| 'shoes'::text)".to_string(),
        ],
    };
    assert!(!plan.uses_seq_scan());
}

#[test]
fn explain_plan_parses_pretty_printed_json() {
    let plan = ExplainPlan {
        lines: vec![
            "[".to_string(),
            "  {".to_string(),
            r#"    "Plan": {"#.to_string(),
            r#"      "Node Type": "Limit","#.to_string(),
            r#"      "Plans": ["#.to_string(),
            "        {".to_string(),
            r#"          "Node Type": "Custom Scan","#.to_string(),
            r#"          "Custom Plan Provider": "ParadeDB Base Scan","#.to_string(),
            r#"          "Exec Method": "TopKScanExecState","#.to_string(),
            r#"          "Scores": true"#.to_string(),
            "        }".to_string(),
            "      ]".to_string(),
            "    }".to_string(),
            "  }".to_string(),
            "]".to_string(),
        ],
    };

    assert!(plan.uses_paradedb_base_scan());
    assert!(!plan.uses_seq_scan());
    assert!(plan.uses_top_k());
    assert!(plan.scores_enabled());
    assert!(plan.assert_top_k_pushdown().is_ok());
    assert!(plan.assert_scores_enabled().is_ok());
}

#[test]
fn explain_plan_json_scores_false_is_not_enabled() {
    let plan = ExplainPlan {
        lines: vec![
            r#"[{"Plan":{"Node Type":"Custom Scan","Custom Plan Provider":"ParadeDB Base Scan","Scores":false}}]"#
                .to_string(),
        ],
    };
    assert!(plan.uses_paradedb_base_scan());
    assert!(!plan.scores_enabled());
    assert!(plan.assert_scores_enabled().is_err());
}

#[test]
fn explain_plan_json_join_scan() {
    let plan = ExplainPlan {
        lines: vec![
            r#"[{"Plan":{"Node Type":"Custom Scan","Custom Plan Provider":"ParadeDB Join Scan","Scores":true}}]"#
                .to_string(),
        ],
    };
    assert!(plan.uses_paradedb_join_scan());
    assert!(!plan.uses_paradedb_base_scan());
    assert!(plan.assert_paradedb_pushdown().is_ok());
    assert!(plan.assert_scores_enabled().is_ok());
}

#[test]
fn explain_plan_accepts_legacy_execution_label() {
    let text_plan = ExplainPlan {
        lines: vec![
            "Custom Scan (ParadeDB Base Scan) on mock_items".to_string(),
            "  Execution: TopKScanExecState".to_string(),
            "  Scores: true".to_string(),
        ],
    };
    assert!(text_plan.uses_top_k());
    assert!(text_plan.assert_top_k_pushdown().is_ok());

    let json_plan = ExplainPlan {
        lines: vec![
            r#"[{"Plan":{"Node Type":"Custom Scan","Custom Plan Provider":"ParadeDB Base Scan","Execution":"TopKScanExecState","Scores":true}}]"#
                .to_string(),
        ],
    };
    assert!(json_plan.uses_top_k());
    assert!(json_plan.assert_top_k_pushdown().is_ok());
}

#[test]
fn explain_plan_detects_paradedb_aggregate_scan_text_and_json() {
    let text_plan = ExplainPlan {
        lines: vec![
            "Custom Scan (ParadeDB Aggregate Scan) on p5_live_facets_items  (cost=0.00..0.00 rows=1 width=32)".into(),
            r#"  Output: pdb.agg('{"terms":{"field":"category","size":10}}'::jsonb, 'transaction')"#.into(),
            "  Index: p5_live_facets_items_idx".into(),
        ],
    };
    assert!(text_plan.uses_paradedb_aggregate_scan());
    assert!(text_plan.uses_paradedb_scan());
    assert!(!text_plan.uses_paradedb_base_scan());
    assert!(!text_plan.uses_paradedb_join_scan());
    assert!(!text_plan.uses_seq_scan());
    assert!(text_plan.assert_paradedb_pushdown().is_ok());
    assert!(text_plan.assert_paradedb_aggregate_scan().is_ok());

    let json_plan = ExplainPlan {
        lines: vec![
            r#"[{"Plan":{"Node Type":"Custom Scan","Custom Plan Provider":"ParadeDB Aggregate Scan","Relation Name":"p5_live_facets_items"}}]"#.into(),
        ],
    };
    assert!(json_plan.uses_paradedb_aggregate_scan());
    assert!(json_plan.uses_paradedb_scan());
    assert!(!json_plan.uses_paradedb_base_scan());
    assert!(!json_plan.uses_paradedb_join_scan());
    assert!(json_plan.assert_paradedb_pushdown().is_ok());
    assert!(json_plan.assert_paradedb_aggregate_scan().is_ok());

    // Base Scan is NOT an Aggregate Scan
    let base_plan = ExplainPlan {
        lines: vec![
            "Custom Scan (ParadeDB Base Scan) on mock_items".into(),
            "  Exec Method: TopKScanExecState".into(),
        ],
    };
    assert!(!base_plan.uses_paradedb_aggregate_scan());
    assert!(base_plan.assert_paradedb_aggregate_scan().is_err());
}

#[test]
fn explain_plan_counts_hybrid_top_k_scans_and_detects_normal_scan() {
    let good_hybrid = ExplainPlan {
        lines: vec![
            "CTE text".into(),
            "  ->  Custom Scan (ParadeDB Base Scan) on items".into(),
            "        Exec Method: TopKScanExecState".into(),
            "CTE vector".into(),
            "  ->  Custom Scan (ParadeDB Base Scan) on items".into(),
            "        Exec Method: TopKScanExecState".into(),
        ],
    };
    assert_eq!(good_hybrid.top_k_scan_count(), 2);
    assert!(!good_hybrid.uses_normal_scan());
    assert!(good_hybrid.assert_top_k_scan_count(2).is_ok());

    let degraded_hybrid = ExplainPlan {
        lines: vec![
            "CTE text".into(),
            "  ->  Custom Scan (ParadeDB Base Scan) on items".into(),
            "        Exec Method: TopKScanExecState".into(),
            "CTE vector".into(),
            "  ->  Sort".into(),
            "        ->  Custom Scan (ParadeDB Base Scan) on items".into(),
            "              Exec Method: NormalScanExecState".into(),
        ],
    };
    assert_eq!(degraded_hybrid.top_k_scan_count(), 1);
    assert!(degraded_hybrid.uses_normal_scan());
    assert!(degraded_hybrid.assert_top_k_scan_count(2).is_err());

    let json_hybrid = ExplainPlan {
        lines: vec![
            r#"[{"Plan":{"Node Type":"Limit","Plans":[{"Node Type":"Custom Scan","Custom Plan Provider":"ParadeDB Base Scan","Exec Method":"TopKScanExecState"},{"Node Type":"Custom Scan","Custom Plan Provider":"ParadeDB Base Scan","Exec Method":"TopKScanExecState"}]}}]"#.into(),
        ],
    };
    assert_eq!(json_hybrid.top_k_scan_count(), 2);
    assert!(json_hybrid.assert_top_k_scan_count(2).is_ok());

    let hybrid_with_outer_seq_scan = ExplainPlan {
        lines: vec![
            "Nested Loop".into(),
            "  ->  Custom Scan (ParadeDB Base Scan) on items".into(),
            "        Exec Method: TopKScanExecState".into(),
            "  ->  Custom Scan (ParadeDB Base Scan) on items".into(),
            "        Exec Method: TopKScanExecState".into(),
            "  ->  Seq Scan on items m".into(),
        ],
    };
    assert!(hybrid_with_outer_seq_scan.uses_seq_scan());
    assert_eq!(hybrid_with_outer_seq_scan.top_k_scan_count(), 2);
    assert!(
        hybrid_with_outer_seq_scan
            .assert_paradedb_pushdown()
            .is_err()
    );
    assert!(
        hybrid_with_outer_seq_scan
            .assert_top_k_scan_count(2)
            .is_ok()
    );
}

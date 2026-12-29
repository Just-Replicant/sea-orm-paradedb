#![cfg(feature = "sea-query-1")]

//! Phase 4 dual parity audit:
//! 1. Full reconciliation of vendored `api.json5` (operators, functions, types/tokenizers).
//! 2. Full walk of the ParadeDB 0.28.3 user-facing `pdb.*` SQL function & view reference,
//!    verifying both the public constant and live SQL rendering for every 0.1.0 symbol.

use std::collections::{BTreeMap, BTreeSet};

use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
use sea_query_paradedb::agg::{self, Agg, AggregateVisibility, FN_AGG, FN_COMBINE_AGG};
use sea_query_paradedb::diagnostics::{
    self, FN_BACKGROUND_LAYER_SIZES, FN_COMBINED_LAYER_SIZES, FN_FIND_CTID, FN_INDEX_CREATED_AT,
    FN_INDEX_CREATED_BY, FN_INDEX_FIELDS, FN_INDEX_INFO, FN_INDEX_SEGMENTS, FN_INDEXES,
    FN_LAYER_SIZES, FN_MERGE_INFO, FN_MERGE_LOCK_GARBAGE_COLLECT, FN_PAGE_INFO, FN_SCHEMA,
    FN_STORAGE_INFO, FN_SYNONYM_EXPANSION, FN_VACUUM_INFO, FN_VECTOR_CLUSTERS, FN_VECTOR_CONFIG,
    FN_VECTOR_DIMS, FN_VECTOR_ESTIMATOR_INFO, FN_VECTOR_INFO, FN_VERIFY_ALL_INDEXES,
    FN_VERIFY_INDEX, FN_VERSION_INFO, VIEW_INDEX_LAYER_INFO, VerifyAllIndexesOptions,
    VerifyIndexOptions,
};
use sea_query_paradedb::expr::{
    OP_AND, OP_OR, OP_PHRASE, OP_PROXIMITY, OP_PROXIMITY_ORD, OP_SEARCH, OP_TERM, PDB_TYPE_BOOST,
    PDB_TYPE_CONST, PDB_TYPE_FUZZY, PDB_TYPE_QUERY, PDB_TYPE_SLOP, ParadeDbExpr,
};
use sea_query_paradedb::proximity::{
    self, FN_PROX_ARRAY, FN_PROX_CLAUSE, FN_PROX_CLAUSE_IN_ORDER, FN_PROX_NOT, FN_PROX_REGEX,
    FN_PROX_TERM, FN_PROXIMITY, FN_PROXIMITY_IN_ORDER,
};
use sea_query_paradedb::range::{BoundRange, RangeLimit};
use sea_query_paradedb::scoring::{
    self, FN_EXPLAIN_SCORE, FN_SCORE, FN_SNIPPET, FN_SNIPPET_POSITIONS, FN_SNIPPETS,
    SnippetOptions, SnippetPositionsOptions, SnippetsOptions,
};
use sea_query_paradedb::search::{
    self, FN_ALL, FN_EMPTY, FN_EXISTS, FN_FUZZY_TERM, FN_MATCH, FN_MATCH_CONJUNCTION,
    FN_MATCH_DISJUNCTION, FN_MORE_LIKE_THIS, FN_PARSE, FN_PARSE_WITH_FIELD, FN_PHRASE,
    FN_PHRASE_ARRAY, FN_PHRASE_PREFIX, FN_RANGE, FN_RANGE_TERM, FN_REGEX, FN_REGEX_PHRASE, FN_TERM,
    FN_TERM_SET, FuzzyTermOptions, MatchOptions, MoreLikeThisOptions, ParseOptions,
    RangeTermRelation, RegexPhraseOptions,
};
use sea_query_paradedb::synonym::{self, FN_EXPAND};
use sea_query_paradedb::tokenizer::{
    ChineseCompatibleOptions, EdgeNgramOptions, IcuOptions, JiebaOptions, LinderaLanguage,
    LinderaOptions, LiteralNormalizedOptions, LiteralOptions, NgramOptions,
    PDB_TYPE_TOKENIZER_ALIAS, PDB_TYPE_TOKENIZER_CHINESE_COMPATIBLE, PDB_TYPE_TOKENIZER_EDGE_NGRAM,
    PDB_TYPE_TOKENIZER_ICU, PDB_TYPE_TOKENIZER_JIEBA, PDB_TYPE_TOKENIZER_LINDERA,
    PDB_TYPE_TOKENIZER_LITERAL, PDB_TYPE_TOKENIZER_LITERAL_NORMALIZED, PDB_TYPE_TOKENIZER_NGRAM,
    PDB_TYPE_TOKENIZER_REGEX, PDB_TYPE_TOKENIZER_SIMPLE, PDB_TYPE_TOKENIZER_SOURCE_CODE,
    PDB_TYPE_TOKENIZER_UNICODE_WORDS, PDB_TYPE_TOKENIZER_WHITESPACE, RegexPatternOptions,
    SimpleOptions, SourceCodeOptions, Tokenizer, UnicodeWordsOptions, WhitespaceOptions,
};
use sea_query_paradedb::vector::{OP_COSINE_DISTANCE, OP_INNER_PRODUCT, OP_L2_DISTANCE};

#[derive(serde::Deserialize)]
struct ApiManifest {
    operators: BTreeMap<String, String>,
    functions: BTreeMap<String, String>,
    types: BTreeMap<String, String>,
}

fn render_where(expr: Expr) -> String {
    let (sql, _) = Query::select()
        .column(Alias::new("id"))
        .from(Alias::new("mock_items"))
        .and_where(expr)
        .build(PostgresQueryBuilder);
    sql
}

fn render_select_expr(expr: Expr) -> String {
    let (sql, _) = Query::select()
        .expr(expr)
        .from(Alias::new("mock_items"))
        .build(PostgresQueryBuilder);
    sql
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Returns `true` when `sql` contains `name` as a whole SQL symbol.
///
/// `pdb.term` does not match `pdb.term_set`, and `pdb.regex` does not match
/// `pdb.regex_phrase`.
fn sql_has_symbol(sql: &str, name: &str) -> bool {
    let haystack = sql.as_bytes();
    let needle = name.as_bytes();
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .enumerate()
        .any(|(idx, window)| {
            if window != needle {
                return false;
            }
            let before_ok = idx == 0 || !is_ident_byte(haystack[idx - 1]);
            let after = idx + needle.len();
            let after_ok = after == haystack.len() || !is_ident_byte(haystack[after]);
            before_ok && after_ok
        })
}

/// User-facing 0.1.0 `pdb.*` names from the ParadeDB SQL Function Reference,
/// scoring/synonym pages, and the related `pdb.index_layer_info` view.
const SQL_FUNCTION_REFERENCE_010: &[&str] = &[
    "pdb.all",
    "pdb.empty",
    "pdb.exists",
    "pdb.parse",
    "pdb.parse_with_field",
    "pdb.match",
    "pdb.match_disjunction",
    "pdb.match_conjunction",
    "pdb.fuzzy_term",
    "pdb.term",
    "pdb.term_set",
    "pdb.range",
    "pdb.range_term",
    "pdb.phrase",
    "pdb.phrase_array",
    "pdb.phrase_prefix",
    "pdb.regex",
    "pdb.regex_phrase",
    "pdb.more_like_this",
    "pdb.prox_term",
    "pdb.prox_regex",
    "pdb.prox_array",
    "pdb.prox_clause",
    "pdb.prox_clause_in_order",
    "pdb.prox_not",
    "pdb.proximity",
    "pdb.proximity_in_order",
    "pdb.score",
    "pdb.explain_score",
    "pdb.snippet",
    "pdb.snippets",
    "pdb.snippet_positions",
    "pdb.expand",
    "pdb.schema",
    "pdb.index_fields",
    "pdb.verify_index",
    "pdb.verify_all_indexes",
    "pdb.index_segments",
    "pdb.indexes",
    "pdb.index_info",
    "pdb.vector_info",
    "pdb.vector_config",
    "pdb.vector_clusters",
    "pdb.vector_estimator_info",
    "pdb.vector_dims",
    "pdb.merge_info",
    "pdb.vacuum_info",
    "pdb.layer_sizes",
    "pdb.background_layer_sizes",
    "pdb.combined_layer_sizes",
    "pdb.storage_info",
    "pdb.page_info",
    "pdb.find_ctid",
    "pdb.index_created_at",
    "pdb.index_created_by",
    "pdb.version_info",
    "pdb.merge_lock_garbage_collect",
    "pdb.synonym_expansion",
    "pdb.index_layer_info",
];

const SQL_FUNCTION_REFERENCE_PHASE5: &[&str] = &["pdb.agg", "pdb.combine_agg"];

#[test]
fn root_and_crate_api_json5_are_identical() {
    let crate_raw = include_str!("../api.json5");
    let root_raw = include_str!("../../../api.json5");
    assert_eq!(
        crate_raw, root_raw,
        "workspace root api.json5 and crates/sea-query-paradedb/api.json5 have drifted"
    );
}

#[test]
fn api_json5_full_reconciliation() {
    let manifest: ApiManifest =
        json5::from_str(include_str!("../api.json5")).expect("valid api.json5");

    let implemented_ops: BTreeMap<&str, &str> = BTreeMap::from([
        ("OP_SEARCH", OP_SEARCH),
        ("OP_AND", OP_AND),
        ("OP_OR", OP_OR),
        ("OP_PHRASE", OP_PHRASE),
        ("OP_PROXIMITY", OP_PROXIMITY),
        ("OP_PROXIMITY_ORD", OP_PROXIMITY_ORD),
        ("OP_TERM", OP_TERM),
        ("OP_L2_DISTANCE", OP_L2_DISTANCE),
        ("OP_COSINE_DISTANCE", OP_COSINE_DISTANCE),
        ("OP_INNER_PRODUCT", OP_INNER_PRODUCT),
    ]);

    for (key, spec_val) in &manifest.operators {
        let const_val = implemented_ops
            .get(key.as_str())
            .unwrap_or_else(|| panic!("untracked operator {key} = {spec_val:?} in api.json5"));
        assert_eq!(
            *const_val,
            spec_val.as_str(),
            "operator constant mismatch for {key}"
        );
    }
    assert_eq!(
        implemented_ops.len(),
        manifest.operators.len(),
        "stale operator entry in parity audit"
    );

    let implemented_fns: BTreeMap<&str, &str> = BTreeMap::from([
        ("FN_ALL", FN_ALL),
        ("FN_PARSE", FN_PARSE),
        ("FN_PHRASE_PREFIX", FN_PHRASE_PREFIX),
        ("FN_REGEX_PHRASE", FN_REGEX_PHRASE),
        ("FN_REGEX", FN_REGEX),
        ("FN_MORE_LIKE_THIS", FN_MORE_LIKE_THIS),
        ("FN_EXISTS", FN_EXISTS),
        ("FN_PROX_REGEX", FN_PROX_REGEX),
        ("FN_PROX_ARRAY", FN_PROX_ARRAY),
        ("FN_PROX_NOT", FN_PROX_NOT),
        ("FN_RANGE_TERM", FN_RANGE_TERM),
        ("FN_TERM_SET", FN_TERM_SET),
        ("FN_EXPAND", FN_EXPAND),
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
        ("FN_AGG", FN_AGG),
        ("FN_COMBINE_AGG", FN_COMBINE_AGG),
    ]);

    for (key, spec_val) in &manifest.functions {
        let const_val = implemented_fns
            .get(key.as_str())
            .unwrap_or_else(|| panic!("untracked function {key} = {spec_val:?} in api.json5"));
        assert_eq!(
            *const_val,
            spec_val.as_str(),
            "function constant mismatch for {key}"
        );
    }
    assert_eq!(
        implemented_fns.len(),
        manifest.functions.len(),
        "stale function entry in parity audit"
    );

    let implemented_types: BTreeMap<&str, &str> = BTreeMap::from([
        ("PDB_TYPE_BOOST", PDB_TYPE_BOOST),
        ("PDB_TYPE_CONST", PDB_TYPE_CONST),
        ("PDB_TYPE_FUZZY", PDB_TYPE_FUZZY),
        ("PDB_TYPE_SLOP", PDB_TYPE_SLOP),
        ("PDB_TYPE_QUERY", PDB_TYPE_QUERY),
        ("PDB_TYPE_TOKENIZER_ALIAS", PDB_TYPE_TOKENIZER_ALIAS),
        (
            "PDB_TYPE_TOKENIZER_CHINESE_COMPATIBLE",
            PDB_TYPE_TOKENIZER_CHINESE_COMPATIBLE,
        ),
        ("PDB_TYPE_TOKENIZER_JIEBA", PDB_TYPE_TOKENIZER_JIEBA),
        ("PDB_TYPE_TOKENIZER_LINDERA", PDB_TYPE_TOKENIZER_LINDERA),
        ("PDB_TYPE_TOKENIZER_LITERAL", PDB_TYPE_TOKENIZER_LITERAL),
        (
            "PDB_TYPE_TOKENIZER_LITERAL_NORMALIZED",
            PDB_TYPE_TOKENIZER_LITERAL_NORMALIZED,
        ),
        ("PDB_TYPE_TOKENIZER_NGRAM", PDB_TYPE_TOKENIZER_NGRAM),
        ("PDB_TYPE_TOKENIZER_REGEX", PDB_TYPE_TOKENIZER_REGEX),
        ("PDB_TYPE_TOKENIZER_SIMPLE", PDB_TYPE_TOKENIZER_SIMPLE),
        (
            "PDB_TYPE_TOKENIZER_SOURCE_CODE",
            PDB_TYPE_TOKENIZER_SOURCE_CODE,
        ),
        (
            "PDB_TYPE_TOKENIZER_UNICODE_WORDS",
            PDB_TYPE_TOKENIZER_UNICODE_WORDS,
        ),
        (
            "PDB_TYPE_TOKENIZER_WHITESPACE",
            PDB_TYPE_TOKENIZER_WHITESPACE,
        ),
        ("PDB_TYPE_TOKENIZER_ICU", PDB_TYPE_TOKENIZER_ICU),
        (
            "PDB_TYPE_TOKENIZER_EDGE_NGRAM",
            PDB_TYPE_TOKENIZER_EDGE_NGRAM,
        ),
        (
            "PDB_TYPE_JSON_DYNAMIC",
            sea_query_paradedb::json::PDB_TYPE_JSON_DYNAMIC,
        ),
    ]);

    for (key, spec_val) in &manifest.types {
        let const_val = implemented_types
            .get(key.as_str())
            .unwrap_or_else(|| panic!("untracked type {key} = {spec_val:?} in api.json5"));
        assert_eq!(
            *const_val,
            spec_val.as_str(),
            "type constant mismatch for {key}"
        );
    }
    assert_eq!(
        implemented_types.len(),
        manifest.types.len(),
        "stale type entry in parity audit"
    );
}

#[test]
fn full_sql_function_reference_walk_renders_every_010_symbol() {
    let col = || Expr::col(Alias::new("description"));
    let rating = || Expr::col(Alias::new("rating"));
    let id_col = || Expr::col(Alias::new("id"));
    let int_range = BoundRange::int4(RangeLimit::Inclusive(3), RangeLimit::Inclusive(5)).unwrap();

    let t_run = || proximity::prox_term("running").unwrap();
    let t_shoes = || proximity::prox_term("shoes").unwrap();
    let t_trail = || proximity::prox_term("trail").unwrap();
    let t_boots = || proximity::prox_term("boots").unwrap();

    let checks: Vec<(&str, String)> = vec![
        // Query builders
        (FN_ALL, render_where(id_col().pdb_search(search::all()))),
        (FN_EMPTY, render_where(id_col().pdb_search(search::empty()))),
        (
            FN_PARSE,
            render_where(
                col().pdb_search(search::parse("running shoes", ParseOptions::default()).unwrap()),
            ),
        ),
        (
            FN_PARSE_WITH_FIELD,
            render_where(col().pdb_search(
                search::parse_with_field("running shoes", ParseOptions::default()).unwrap(),
            )),
        ),
        (
            FN_MATCH,
            render_where(col().pdb_search(
                search::match_query("running shoes", MatchOptions::default()).unwrap(),
            )),
        ),
        (
            FN_MATCH_DISJUNCTION,
            render_where(col().pdb_search(search::match_disjunction("running shoes").unwrap())),
        ),
        (
            FN_MATCH_CONJUNCTION,
            render_where(col().pdb_search(search::match_conjunction("running shoes").unwrap())),
        ),
        (
            FN_TERM,
            render_where(col().pdb_search(search::term("shoes"))),
        ),
        (
            FN_TERM_SET,
            render_where(rating().pdb_search(search::term_set([4_i32, 5_i32]))),
        ),
        (
            FN_FUZZY_TERM,
            render_where(
                col().pdb_search(search::fuzzy_term("shoes", FuzzyTermOptions::default()).unwrap()),
            ),
        ),
        (
            FN_PHRASE,
            render_where(col().pdb_search(search::phrase("running shoes", None).unwrap())),
        ),
        (
            FN_PHRASE_ARRAY,
            render_where(col().pdb_search(search::phrase_array(["running", "shoes"]).unwrap())),
        ),
        (
            FN_PHRASE_PREFIX,
            render_where(col().pdb_search(search::phrase_prefix(["running", "sh"], None).unwrap())),
        ),
        (
            FN_REGEX,
            render_where(col().pdb_search(search::regex("run.*").unwrap())),
        ),
        (
            FN_REGEX_PHRASE,
            render_where(col().pdb_search(
                search::regex_phrase(["run.*", "shoe.*"], RegexPhraseOptions::default()).unwrap(),
            )),
        ),
        (
            FN_RANGE,
            render_where(rating().pdb_search(search::range(int_range.clone()))),
        ),
        (
            FN_RANGE_TERM,
            render_where(
                rating().pdb_search(search::range_term(int_range, RangeTermRelation::Intersects)),
            ),
        ),
        (
            FN_MORE_LIKE_THIS,
            render_where(id_col().pdb_search(
                search::more_like_this_id(1_i32, MoreLikeThisOptions::default()).unwrap(),
            )),
        ),
        (FN_EXISTS, render_where(col().pdb_search(search::exists()))),
        (
            FN_EXPAND,
            render_where(
                col().pdb_search(
                    synonym::expand_subquery(
                        "footwear",
                        Alias::new("rule"),
                        Alias::new("shop_synonyms"),
                    )
                    .unwrap(),
                ),
            ),
        ),
        // Proximity builders
        (
            FN_PROX_TERM,
            render_where(col().pdb_search(t_run().within(2, t_shoes()))),
        ),
        (
            FN_PROX_REGEX,
            render_where(
                col().pdb_search(
                    proximity::prox_regex("run.*", None)
                        .unwrap()
                        .within(2, t_shoes()),
                ),
            ),
        ),
        (
            FN_PROX_ARRAY,
            render_where(
                col().pdb_search(
                    proximity::prox_array([t_run(), t_trail()])
                        .unwrap()
                        .within(2, t_shoes()),
                ),
            ),
        ),
        (
            FN_PROX_NOT,
            render_where(col().pdb_search(
                t_run().within(2, proximity::prox_not(t_shoes(), t_boots(), None, None)),
            )),
        ),
        (
            FN_PROX_CLAUSE,
            render_where(col().pdb_search(proximity::prox_clause(t_run(), 2, t_shoes()))),
        ),
        (
            FN_PROX_CLAUSE_IN_ORDER,
            render_where(col().pdb_search(proximity::prox_clause_in_order(t_run(), 2, t_shoes()))),
        ),
        (
            FN_PROXIMITY,
            render_where(
                col().pdb_search(proximity::proximity(proximity::prox_clause(
                    t_run(),
                    2,
                    t_shoes(),
                ))),
            ),
        ),
        (
            FN_PROXIMITY_IN_ORDER,
            render_where(col().pdb_search(proximity::proximity_in_order(t_run(), 2, t_shoes()))),
        ),
        // Scoring & highlighting
        (FN_SCORE, render_select_expr(scoring::score("id"))),
        (
            FN_EXPLAIN_SCORE,
            render_select_expr(scoring::explain_score("id")),
        ),
        (
            FN_SNIPPET,
            render_select_expr(scoring::snippet("description", SnippetOptions::default()).unwrap()),
        ),
        (
            FN_SNIPPETS,
            render_select_expr(
                scoring::snippets("description", SnippetsOptions::default()).unwrap(),
            ),
        ),
        (
            FN_SNIPPET_POSITIONS,
            render_select_expr(
                scoring::snippet_positions("description", SnippetPositionsOptions::default())
                    .unwrap(),
            ),
        ),
        // Diagnostics, metadata, verification, vector & storage inspection
        (FN_INDEXES, diagnostics::indexes_query().sql),
        (
            FN_SCHEMA,
            diagnostics::schema_query("search_idx").unwrap().sql,
        ),
        (
            FN_INDEX_FIELDS,
            diagnostics::index_fields_query("search_idx").unwrap().sql,
        ),
        (
            FN_INDEX_SEGMENTS,
            diagnostics::index_segments_query("search_idx").unwrap().sql,
        ),
        (
            FN_INDEX_INFO,
            diagnostics::index_info_query("search_idx", None)
                .unwrap()
                .sql,
        ),
        (
            FN_INDEX_CREATED_AT,
            diagnostics::index_created_at_query("search_idx")
                .unwrap()
                .sql,
        ),
        (
            FN_INDEX_CREATED_BY,
            diagnostics::index_created_by_query("search_idx")
                .unwrap()
                .sql,
        ),
        (FN_VERSION_INFO, diagnostics::version_info_query().sql),
        (
            FN_VERIFY_INDEX,
            diagnostics::verify_index_query("search_idx", VerifyIndexOptions::default())
                .unwrap()
                .sql,
        ),
        (
            FN_VERIFY_ALL_INDEXES,
            diagnostics::verify_all_indexes_query(VerifyAllIndexesOptions::default())
                .unwrap()
                .sql,
        ),
        (
            FN_SYNONYM_EXPANSION,
            diagnostics::synonym_expansion_query("syn_idx", "shoes")
                .unwrap()
                .sql,
        ),
        (
            FN_VECTOR_INFO,
            diagnostics::vector_info_query("search_idx", "embedding")
                .unwrap()
                .sql,
        ),
        (
            FN_VECTOR_CONFIG,
            diagnostics::vector_config_query("search_idx", "embedding")
                .unwrap()
                .sql,
        ),
        (
            FN_VECTOR_CLUSTERS,
            diagnostics::vector_clusters_query("search_idx", "embedding")
                .unwrap()
                .sql,
        ),
        (
            FN_VECTOR_ESTIMATOR_INFO,
            diagnostics::vector_estimator_info_query("search_idx", "embedding", None)
                .unwrap()
                .sql,
        ),
        (
            FN_VECTOR_DIMS,
            render_select_expr(diagnostics::vector_dims_expr(Expr::col(Alias::new(
                "embedding",
            )))),
        ),
        (
            FN_MERGE_INFO,
            diagnostics::merge_info_query("search_idx").unwrap().sql,
        ),
        (
            FN_VACUUM_INFO,
            diagnostics::vacuum_info_query("search_idx").unwrap().sql,
        ),
        (
            FN_LAYER_SIZES,
            diagnostics::layer_sizes_query("search_idx").unwrap().sql,
        ),
        (
            FN_BACKGROUND_LAYER_SIZES,
            diagnostics::background_layer_sizes_query("search_idx")
                .unwrap()
                .sql,
        ),
        (
            FN_COMBINED_LAYER_SIZES,
            diagnostics::combined_layer_sizes_query("search_idx")
                .unwrap()
                .sql,
        ),
        (
            FN_STORAGE_INFO,
            diagnostics::storage_info_query("search_idx").unwrap().sql,
        ),
        (
            FN_PAGE_INFO,
            diagnostics::page_info_query("search_idx", 0).unwrap().sql,
        ),
        (
            FN_FIND_CTID,
            diagnostics::find_ctid_query("search_idx", "(0,1)")
                .unwrap()
                .sql,
        ),
        (
            FN_MERGE_LOCK_GARBAGE_COLLECT,
            diagnostics::merge_lock_garbage_collect_query("search_idx")
                .unwrap()
                .sql,
        ),
        (
            VIEW_INDEX_LAYER_INFO,
            diagnostics::index_layer_info_query().sql,
        ),
        (
            FN_AGG,
            render_select_expr(
                agg::try_agg(Agg::value_count("id"), AggregateVisibility::Transaction)
                    .unwrap()
                    .try_over()
                    .unwrap(),
            ),
        ),
        (
            FN_COMBINE_AGG,
            render_select_expr(
                agg::combine_agg(
                    agg::try_agg(Agg::value_count("id"), AggregateVisibility::Transaction).unwrap(),
                )
                .unwrap()
                .try_over()
                .unwrap(),
            ),
        ),
    ];

    let mut seen = BTreeSet::new();
    for (name, sql) in &checks {
        assert!(seen.insert(*name), "duplicate entry in parity walk: {name}");
        assert!(
            sql_has_symbol(sql, name),
            "expected rendered SQL for {name} to contain the exact symbol {name:?}, got: {sql}"
        );
    }

    let expected: BTreeSet<&str> = SQL_FUNCTION_REFERENCE_010
        .iter()
        .chain(SQL_FUNCTION_REFERENCE_PHASE5.iter())
        .copied()
        .collect();
    assert_eq!(
        seen, expected,
        "parity walk drifted from the vendored SQL Function Reference list"
    );

    let doc_sql = render_where(
        id_col()
            .pdb_more_like_this_doc(
                &serde_json::json!({"description": "running shoes"}),
                MoreLikeThisOptions::default(),
            )
            .unwrap(),
    );
    assert!(
        sql_has_symbol(&doc_sql, FN_MORE_LIKE_THIS),
        "document more_like_this must render pdb.more_like_this, got: {doc_sql}"
    );
    assert!(
        doc_sql.contains("$1::text"),
        "document more_like_this must cast JSON as text, got: {doc_sql}"
    );
}

#[test]
fn sql_symbol_match_does_not_confuse_prefix_names() {
    assert!(sql_has_symbol(r#"SELECT pdb.term($1)"#, "pdb.term"));
    assert!(!sql_has_symbol(r#"SELECT pdb.term_set($1)"#, "pdb.term"));
    assert!(sql_has_symbol(
        r#"SELECT pdb.regex_phrase($1)"#,
        "pdb.regex_phrase"
    ));
    assert!(!sql_has_symbol(
        r#"SELECT pdb.regex_phrase($1)"#,
        "pdb.regex"
    ));
}

#[test]
fn tokenizer_and_modifier_casts_render_every_010_type() {
    let tokenizers = [
        (
            PDB_TYPE_TOKENIZER_UNICODE_WORDS,
            Tokenizer::unicode_words(UnicodeWordsOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_SIMPLE,
            Tokenizer::simple(SimpleOptions::default().stemmer("english")),
        ),
        (
            PDB_TYPE_TOKENIZER_ICU,
            Tokenizer::icu(IcuOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_CHINESE_COMPATIBLE,
            Tokenizer::chinese_compatible(ChineseCompatibleOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_JIEBA,
            Tokenizer::jieba(JiebaOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_LINDERA,
            Tokenizer::lindera(LinderaLanguage::Japanese, LinderaOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_LITERAL,
            Tokenizer::literal(LiteralOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_LITERAL_NORMALIZED,
            Tokenizer::literal_normalized(LiteralNormalizedOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_NGRAM,
            Tokenizer::ngram_with(2, 3, NgramOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_EDGE_NGRAM,
            Tokenizer::edge_ngram_with(2, 5, EdgeNgramOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_REGEX,
            Tokenizer::regex_pattern_with(r"\w+", RegexPatternOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_SOURCE_CODE,
            Tokenizer::source_code(SourceCodeOptions::default()),
        ),
        (
            PDB_TYPE_TOKENIZER_WHITESPACE,
            Tokenizer::whitespace(WhitespaceOptions::default()),
        ),
    ];

    for (name, tokenizer) in tokenizers {
        let sql = tokenizer.to_sql_cast().unwrap();
        assert!(
            sql_has_symbol(&sql, name),
            "tokenizer cast for {name} rendered {sql}"
        );
    }

    let alias_sql = render_where(
        Expr::col(Alias::new("description"))
            .pdb_alias("description_simple")
            .unwrap()
            .pdb_match_any("running"),
    );
    assert!(
        sql_has_symbol(&alias_sql, PDB_TYPE_TOKENIZER_ALIAS),
        "expected pdb.alias cast, got: {alias_sql}"
    );

    let boosted = render_where(
        Expr::col(Alias::new("description"))
            .pdb_match_any(search::boost("running shoes", 2.0).unwrap()),
    );
    assert!(sql_has_symbol(&boosted, PDB_TYPE_BOOST), "{boosted}");

    let constant = render_where(
        Expr::col(Alias::new("description"))
            .pdb_match_any(search::const_score("running shoes", 1.0).unwrap()),
    );
    assert!(sql_has_symbol(&constant, PDB_TYPE_CONST), "{constant}");

    let fuzzy = render_where(
        Expr::col(Alias::new("description")).pdb_match_any(search::fuzzy("runing", 1).unwrap()),
    );
    assert!(sql_has_symbol(&fuzzy, PDB_TYPE_FUZZY), "{fuzzy}");

    let slop = render_where(
        Expr::col(Alias::new("description")).pdb_phrase(search::slop("running shoes", 1)),
    );
    assert!(sql_has_symbol(&slop, PDB_TYPE_SLOP), "{slop}");

    assert_eq!(PDB_TYPE_QUERY, "pdb.query");
    let query_sql = render_where(Expr::col(Alias::new("id")).pdb_search(search::all()));
    assert!(
        query_sql.contains("@@@"),
        "pdb.query builders must feed the @@@ operator, got: {query_sql}"
    );
}

#[test]
fn more_like_this_document_form_renders_text_cast() {
    let sql = render_where(
        Expr::col(Alias::new("id"))
            .pdb_more_like_this_doc(
                &serde_json::json!({"description": "running shoes"}),
                MoreLikeThisOptions::default(),
            )
            .unwrap(),
    );
    assert!(
        sql_has_symbol(&sql, "pdb.more_like_this"),
        "expected pdb.more_like_this document form, got: {sql}"
    );
    assert!(
        sql.contains("$1::text"),
        "document more_like_this must cast JSON as text, got: {sql}"
    );
}

fn crate_test_corpus() -> String {
    [
        include_str!("phase1_snapshots.rs"),
        include_str!("phase2_snapshots.rs"),
        include_str!("phase3_snapshots.rs"),
        include_str!("phase5_snapshots.rs"),
        include_str!("v030_snapshots.rs"),
        include_str!("readme_quickstart.rs"),
        include_str!("../examples/create_index.rs"),
    ]
    .join("\n")
}

fn operator_appears(corpus: &str, operator: &str) -> bool {
    match operator {
        "##" => corpus
            .match_indices("##")
            .any(|(idx, _)| corpus.as_bytes().get(idx + 2) != Some(&b'>')),
        other => corpus.contains(other),
    }
}

#[test]
fn every_010_symbol_has_snapshot_or_example_coverage() {
    let corpus = crate_test_corpus();
    let manifest: ApiManifest =
        json5::from_str(include_str!("../api.json5")).expect("valid api.json5");

    for operator in manifest.operators.values() {
        assert!(
            operator_appears(&corpus, operator),
            "operator {operator} has no snapshot or example coverage"
        );
    }

    for function in manifest.functions.values() {
        assert!(
            sql_has_symbol(&corpus, function),
            "function {function} has no snapshot or example coverage"
        );
    }
    for function in SQL_FUNCTION_REFERENCE_010 {
        assert!(
            sql_has_symbol(&corpus, function),
            "SQL function reference name {function} has no snapshot or example coverage"
        );
    }

    for ty in manifest.types.values() {
        if ty == "pdb.query" {
            assert!(
                corpus.contains("PDB_TYPE_QUERY") || corpus.contains("pdb.query"),
                "pdb.query type has no snapshot or example coverage"
            );
            continue;
        }
        assert!(
            sql_has_symbol(&corpus, ty),
            "0.1.0 type {ty} has no snapshot or example coverage"
        );
    }

    assert!(
        corpus.contains("more_like_this_doc") || corpus.contains("$1::text"),
        "pdb.more_like_this document form has no snapshot or example coverage"
    );
}

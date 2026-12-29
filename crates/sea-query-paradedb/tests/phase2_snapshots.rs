#![cfg(feature = "sea-query-1")]

use insta::assert_snapshot;
use sea_query::{Expr, Iden, PostgresQueryBuilder, Query, Value};
use sea_query_paradedb::ValidationError;
use sea_query_paradedb::expr::{
    FuzzyOptions, OP_AND, OP_OR, OP_PHRASE, OP_PROXIMITY, OP_PROXIMITY_ORD, OP_SEARCH, OP_TERM,
    PDB_TYPE_BOOST, PDB_TYPE_CONST, PDB_TYPE_FUZZY, PDB_TYPE_QUERY, PDB_TYPE_SLOP, ParadeDbExpr,
};
use sea_query_paradedb::proximity::{
    FN_PROX_ARRAY, FN_PROX_NOT, FN_PROX_REGEX, ProximityExpr, prox_array, prox_clause,
    prox_clause_in_order, prox_not, prox_regex, prox_term, proximity, proximity_clause,
    proximity_in_order,
};
use sea_query_paradedb::range::{BoundRange, RangeLimit};
use sea_query_paradedb::search::{
    self, FN_ALL, FN_EXISTS, FN_EXPAND, FN_MORE_LIKE_THIS, FN_PARSE, FN_PHRASE_PREFIX,
    FN_RANGE_TERM, FN_REGEX, FN_REGEX_PHRASE, FN_TERM_SET, FuzzyTermOptions, MAX_PARSE_QUERY_LEN,
    MAX_REGEX_PATTERN_LEN, MatchOptions, MoreLikeThisOptions, ParseOptions, RangeTermRelation,
    RegexPhraseOptions,
};
use sea_query_paradedb::tokenizer::{
    ChineseConvert, JiebaOptions, LinderaLanguage, LinderaOptions, LiteralOptions, NgramOptions,
    SimpleOptions, Tokenizer, UnicodeWordsOptions, WhitespaceOptions,
};
use std::collections::BTreeMap;

#[derive(Iden)]
enum MockItems {
    Table,
    Id,
    Description,
    Category,
    Rating,
    WeightRange,
}

#[derive(Iden)]
enum ShopSynonyms {
    Table,
    Rule,
}

fn select_where(cond: Expr) -> (String, sea_query::Values) {
    Query::select()
        .column(MockItems::Id)
        .from(MockItems::Table)
        .and_where(cond)
        .build(PostgresQueryBuilder)
}

fn prox_term_ok(term: &str) -> ProximityExpr {
    ProximityExpr::term(term).unwrap()
}

#[test]
fn lexical_operators_and_bound_values() {
    let (sql, vals) =
        select_where(Expr::col(MockItems::Description).pdb_match_any("running shoes"));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ||| $1"#
    );
    assert_eq!(vals.0, vec![Value::from("running shoes")]);

    let (sql, vals) =
        select_where(Expr::col(MockItems::Description).pdb_match_all("running shoes"));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" &&& $1"#
    );
    assert_eq!(vals.0, vec![Value::from("running shoes")]);

    let (sql, vals) = select_where(Expr::col(MockItems::Category).pdb_term("footwear"));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "category" === $1"#
    );
    assert_eq!(vals.0, vec![Value::from("footwear")]);

    let (sql, vals) = select_where(Expr::col(MockItems::Description).pdb_phrase("running shoes"));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ### $1"#
    );
    assert_eq!(vals.0, vec![Value::from("running shoes")]);

    let (sql, vals) =
        select_where(Expr::col(MockItems::Description).pdb_phrase(["running", "shoes"]));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ### $1"#
    );
    assert_eq!(
        vals.0,
        vec![Value::from(vec![
            "running".to_string(),
            "shoes".to_string()
        ])]
    );
}

#[test]
fn term_set_text_numeric_empty_and_aggregate() {
    let (sql, vals) =
        select_where(Expr::col(MockItems::Category).pdb_term_set(["footwear", "apparel"]));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "category" @@@ pdb.term_set($1)"#
    );
    assert_eq!(
        vals.0,
        vec![Value::from(vec![
            "footwear".to_string(),
            "apparel".to_string(),
        ])]
    );

    let (sql, vals) = select_where(Expr::col(MockItems::Rating).pdb_term_set([3_i32, 4, 5]));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "rating" @@@ pdb.term_set($1)"#
    );
    assert_eq!(vals.0, vec![Value::from(vec![3_i32, 4, 5])]);

    let (sql, vals) =
        select_where(Expr::col(MockItems::Category).pdb_term_set(Vec::<String>::new()));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "category" @@@ pdb.term_set($1)"#
    );
    assert_eq!(vals.0, vec![Value::from(Vec::<String>::new())]);

    let (sql, vals) = select_where(Expr::col(MockItems::Rating).pdb_term_set(Vec::<i32>::new()));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "rating" @@@ pdb.term_set($1)"#
    );
    assert_eq!(vals.0, vec![Value::from(Vec::<i32>::new())]);

    let (sql, vals) =
        select_where(Expr::col(MockItems::Category).pdb_term_set(Expr::cust("array_agg(tag)")));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "category" @@@ pdb.term_set(array_agg(tag))"#
    );
    assert!(vals.0.is_empty());
}

#[test]
fn query_builders_all_empty_exists_parse_and_match() {
    let (sql, vals) = select_where(Expr::col(MockItems::Id).pdb_search(search::all()));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "id" @@@ pdb.all()"#
    );
    assert!(vals.0.is_empty());

    let (sql, _) = select_where(Expr::col(MockItems::Id).pdb_search(search::empty()));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "id" @@@ pdb.empty()"#
    );

    let (sql, _) = select_where(Expr::col(MockItems::Description).pdb_search(search::exists()));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.exists()"#
    );

    let (sql, vals) = select_where(search::table_search(
        MockItems::Table,
        search::parse(
            "description:(sleek shoes) AND rating:>3",
            ParseOptions::default(),
        )
        .unwrap(),
    ));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "mock_items" @@@ pdb.parse($1)"#
    );
    assert_eq!(
        vals.0,
        vec![Value::from("description:(sleek shoes) AND rating:>3")]
    );

    let (sql, vals) = select_where(search::table_search(
        ("shop", MockItems::Table),
        search::parse("description:shoes", ParseOptions::default()).unwrap(),
    ));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "shop"."mock_items" @@@ pdb.parse($1)"#
    );
    assert_eq!(vals.0, vec![Value::from("description:shoes")]);

    let (sql, vals) = select_where(search::table_search(
        MockItems::Table,
        search::parse(
            "description:(sleek shoes)",
            ParseOptions::default().lenient(true).conjunction_mode(true),
        )
        .unwrap(),
    ));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "mock_items" @@@ pdb.parse($1, lenient => $2, conjunction_mode => $3)"#
    );
    assert_eq!(
        vals.0,
        vec![
            Value::from("description:(sleek shoes)"),
            Value::from(true),
            Value::from(true),
        ]
    );

    let (sql, vals) = select_where(
        Expr::col(MockItems::Description).pdb_search(
            search::parse_with_field(
                "sleek shoes",
                ParseOptions::default().conjunction_mode(true),
            )
            .unwrap(),
        ),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.parse_with_field($1, conjunction_mode => $2)"#
    );
    assert_eq!(vals.0, vec![Value::from("sleek shoes"), Value::from(true)]);

    let (sql, vals) = select_where(
        Expr::col(MockItems::Description).pdb_search(
            search::match_query(
                "runing shose",
                MatchOptions::default()
                    .tokenizer(Tokenizer::whitespace(WhitespaceOptions::default()))
                    .distance(2)
                    .transposition_cost_one(true)
                    .prefix(false)
                    .conjunction_mode(true),
            )
            .unwrap(),
        ),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.match($1, tokenizer => $2, distance => $3, transposition_cost_one => $4, prefix => $5, conjunction_mode => $6)"#
    );
    assert_eq!(vals.0.len(), 6);
    assert_eq!(
        vals.0[1],
        Value::from(serde_json::json!({"type": "whitespace"}))
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(search::match_disjunction("running shoes").unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.match_disjunction($1)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(search::match_conjunction_array(["running", "shoes"]).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.match_conjunction($1)"#
    );
}

#[test]
fn phrase_regex_range_and_fuzzy_term_builders() {
    let (sql, _) =
        select_where(Expr::col(MockItems::Description).pdb_search(search::term("footwear")));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.term($1)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(search::phrase("shoes running", Some(2)).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.phrase($1)::pdb.slop(2)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(search::phrase_tokens(["shoes", "running"], Some(2)).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.phrase($1, slop => $2)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(search::phrase_array(["running", "shoes"]).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.phrase_array($1)"#
    );

    let (sql, vals) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(search::phrase_prefix(["running", "sh"], Some(50)).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.phrase_prefix($1, max_expansion => $2)"#
    );
    assert_eq!(vals.0.len(), 2);

    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(search::regex("key.*").unwrap().boost(2.0).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.regex($1)::pdb.boost(2)"#
    );

    let (sql, vals) = select_where(
        Expr::col(MockItems::Description).pdb_search(
            search::regex_phrase(
                ["ru.*", "shoes"],
                RegexPhraseOptions::default().slop(1).max_expansions(100),
            )
            .unwrap(),
        ),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.regex_phrase($1, slop => $2, max_expansions => $3)"#
    );
    assert_eq!(vals.0.len(), 3);

    let bound = BoundRange::int4(RangeLimit::Inclusive(3), RangeLimit::Inclusive(5)).unwrap();
    let (sql, vals) =
        select_where(Expr::col(MockItems::Rating).pdb_search(search::range(bound.clone())));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "rating" @@@ pdb.range($1::int4range)"#
    );
    assert_eq!(vals.0, vec![Value::from("[3,5]")]);

    let (sql, vals) =
        select_where(Expr::col(MockItems::Rating).pdb_search(search::range_bound(bound)));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "rating" @@@ pdb.range($1::int4range)"#
    );
    assert_eq!(vals.0, vec![Value::from("[3,5]")]);

    let (sql, vals) =
        select_where(Expr::col(MockItems::WeightRange).pdb_search(search::range_term_value(1_i32)));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "weight_range" @@@ pdb.range_term($1)"#
    );
    assert_eq!(vals.0, vec![Value::from(1_i32)]);

    let intersects =
        BoundRange::int4(RangeLimit::Exclusive(10), RangeLimit::Inclusive(12)).unwrap();
    let (sql, vals) = select_where(Expr::col(MockItems::WeightRange).pdb_search(
        search::range_term(intersects.clone(), RangeTermRelation::Intersects),
    ));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "weight_range" @@@ pdb.range_term($1::int4range, 'Intersects')"#
    );
    assert_eq!(vals.0, vec![Value::from("(10,12]")]);

    let (sql, vals) = select_where(Expr::col(MockItems::WeightRange).pdb_search(
        search::range_term_bound(intersects, RangeTermRelation::Intersects),
    ));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "weight_range" @@@ pdb.range_term($1::int4range, 'Intersects')"#
    );
    assert_eq!(vals.0, vec![Value::from("(10,12]")]);

    let (sql, vals) = select_where(Expr::col(MockItems::WeightRange).pdb_search(
        search::range_term(
            BoundRange::int4(RangeLimit::Inclusive(7), RangeLimit::Inclusive(13)).unwrap(),
            RangeTermRelation::Contains,
        ),
    ));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "weight_range" @@@ pdb.range_term($1::int4range, 'Contains')"#
    );
    assert_eq!(vals.0, vec![Value::from("[7,13]")]);

    let (sql, vals) = select_where(Expr::col(MockItems::WeightRange).pdb_search(
        search::range_term(
            BoundRange::int4(RangeLimit::Inclusive(11), RangeLimit::Inclusive(11)).unwrap(),
            RangeTermRelation::Within,
        ),
    ));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "weight_range" @@@ pdb.range_term($1::int4range, 'Within')"#
    );
    assert_eq!(vals.0, vec![Value::from("[11,11]")]);

    let (sql, vals) = select_where(
        Expr::col(MockItems::Description).pdb_search(
            search::fuzzy_term(
                "shose",
                FuzzyTermOptions::default()
                    .distance(1)
                    .transposition_cost_one(true)
                    .prefix(false),
            )
            .unwrap(),
        ),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.fuzzy_term($1, distance => $2, transposition_cost_one => $3, prefix => $4)"#
    );
    assert_eq!(vals.0.len(), 4);
}

#[test]
fn rhs_modifiers_and_alias_column_cast() {
    let (sql, _) = select_where(
        Expr::col(MockItems::Description).pdb_match_any(search::fuzzy("runing shose", 2).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ||| $1::pdb.fuzzy(2)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_term(search::fuzzy_with("rann", FuzzyOptions::new(1).prefix(true)).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" === $1::pdb.fuzzy(1, t)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description).pdb_term(
            search::fuzzy_with(
                "shose",
                FuzzyOptions::new(1)
                    .prefix(false)
                    .transposition_cost_one(true),
            )
            .unwrap(),
        ),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" === $1::pdb.fuzzy(1, f, t)"#
    );

    // Chained fuzzy + boost
    let (sql, _) = select_where(
        Expr::col(MockItems::Description).pdb_match_any(
            Expr::val("shose")
                .pdb_fuzzy(2)
                .unwrap()
                .pdb_boost(2.5)
                .unwrap(),
        ),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ||| $1::pdb.fuzzy(2)::pdb.boost(2.5)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description).pdb_match_any(search::const_score("shoes", 1.0).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ||| $1::pdb.const(1)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description).pdb_phrase(search::slop("shoes running", 2)),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ### $1::pdb.slop(2)"#
    );

    // Search-time tokenizer cast
    let ws = Tokenizer::whitespace(WhitespaceOptions::default());
    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_match_any(search::tokenize("running shoes", &ws).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ||| $1::pdb.whitespace"#
    );

    let en = Tokenizer::simple(SimpleOptions::default().stemmer("english"));
    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_match_any(Expr::val("running shoes").pdb_tokenize(&en).unwrap()),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ||| $1::pdb.simple('stemmer=english')"#
    );

    // Column alias cast
    let (sql, _) = select_where(
        search::alias(MockItems::Description, "description_simple")
            .unwrap()
            .pdb_match_any("running shoes"),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description"::pdb.alias('description_simple') ||| $1"#
    );
}

#[test]
fn more_like_this_id_and_doc_snapshots() {
    let (sql, vals) = select_where(
        Expr::col(MockItems::Id)
            .pdb_more_like_this_id(
                3_i32,
                MoreLikeThisOptions::default()
                    .fields(["description"])
                    .min_term_frequency(1)
                    .min_doc_frequency(1)
                    .max_doc_frequency(1000)
                    .max_query_terms(25)
                    .min_word_length(3)
                    .max_word_length(40)
                    .stopwords(["the", "a"]),
            )
            .unwrap(),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "id" @@@ pdb.more_like_this($1, fields => $2, min_term_frequency => $3, min_doc_frequency => $4, max_doc_frequency => $5, max_query_terms => $6, min_word_length => $7, max_word_length => $8, stopwords => $9)"#
    );
    assert_eq!(vals.0.len(), 9);

    let doc = serde_json::json!({
        "description": "Sleek running shoes",
        "category": "footwear"
    });
    let (sql, vals) = select_where(
        Expr::col(MockItems::Id)
            .pdb_more_like_this_doc(&doc, MoreLikeThisOptions::default())
            .unwrap(),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "id" @@@ pdb.more_like_this($1::text)"#
    );
    assert_eq!(vals.0, vec![Value::from(doc.to_string())]);
}

#[test]
fn proximity_operators_and_function_forms() {
    let (sql, vals) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(prox_term_ok("sleek").within(1, prox_term_ok("shoes"))),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ ($1 ## $2 ## $3)"#
    );
    assert_eq!(
        vals.0,
        vec![
            Value::from("sleek"),
            Value::from(1_i32),
            Value::from("shoes")
        ]
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description)
            .pdb_search(prox_term_ok("sleek").within_ordered(1, prox_term_ok("shoes"))),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ ($1 ##> $2 ##> $3)"#
    );

    // Chaining with prox_array + prox_regex
    let arr = prox_array([
        prox_term_ok("sneakers"),
        prox_regex("sho.*", Some(100)).unwrap(),
    ])
    .unwrap();
    let chained = prox_term_ok("sleek")
        .within(1, prox_term_ok("running"))
        .within(2, arr);
    let (sql, vals) = select_where(Expr::col(MockItems::Description).pdb_search(chained));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ ($1 ## $2 ## $3 ## $4 ## pdb.prox_array($5, pdb.prox_regex($6, $7)))"#
    );
    assert_eq!(vals.0.len(), 7);

    // Proximity exclusion (pdb.prox_not)
    let (sql, vals) = select_where(Expr::col(MockItems::Description).pdb_search(prox_not(
        prox_term_ok("shoes"),
        prox_term_ok("running"),
        Some(0),
        None,
    )));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.prox_not($1, $2, pre_distance => $3)"#
    );
    assert_eq!(
        vals.0,
        vec![
            Value::from("shoes"),
            Value::from("running"),
            Value::from(0_i32)
        ]
    );

    // Explicit function forms
    let (sql, _) = select_where(Expr::col(MockItems::Description).pdb_search(proximity(
        prox_clause(
            prox_term("sleek").unwrap(),
            1,
            prox_clause_in_order(prox_term_ok("running"), 0, prox_term_ok("shoes")),
        ),
    )));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.proximity(pdb.prox_clause(pdb.prox_term($1), $2, pdb.prox_clause_in_order($3, $4, $5)))"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description).pdb_search(proximity_clause(
            prox_term_ok("sleek"),
            1,
            prox_term_ok("shoes"),
        )),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.proximity($1, $2, $3)"#
    );

    let (sql, _) = select_where(
        Expr::col(MockItems::Description).pdb_search(proximity_in_order(
            prox_term_ok("sleek"),
            1,
            prox_term_ok("shoes"),
        )),
    );
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ pdb.proximity_in_order($1, $2, $3)"#
    );
}

#[test]
fn synonym_expand_subquery_snapshot() {
    let expanded =
        search::expand_subquery("sneakers", ShopSynonyms::Rule, ShopSynonyms::Table).unwrap();
    let (sql, vals) =
        select_where(Expr::col(MockItems::Description).pdb_match_any(expanded.clone()));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" ||| (SELECT pdb.expand($1, "rule") FROM "shop_synonyms")"#
    );
    assert_eq!(vals.0, vec![Value::from("sneakers")]);

    let (sql, vals) = select_where(Expr::col(MockItems::Description).pdb_search(expanded));
    assert_snapshot!(
        sql,
        @r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ (SELECT pdb.expand($1, "rule") FROM "shop_synonyms")"#
    );
    assert_eq!(vals.0, vec![Value::from("sneakers")]);
}

#[test]
fn phase2_validation_errors_are_enforced() {
    // Parse length cap & empty query
    let at_cap = "a".repeat(MAX_PARSE_QUERY_LEN);
    assert!(search::parse(at_cap, ParseOptions::default()).is_ok());

    let over_cap = "a".repeat(MAX_PARSE_QUERY_LEN + 1);
    assert_eq!(
        search::parse(over_cap, ParseOptions::default()).unwrap_err(),
        ValidationError::ParseQueryTooLong { len: 513, max: 512 }
    );
    assert_eq!(
        search::parse("   ", ParseOptions::default()).unwrap_err(),
        ValidationError::EmptyParseQuery
    );
    assert_eq!(
        search::parse_with_field("abcdef", ParseOptions::default().max_length(5)).unwrap_err(),
        ValidationError::ParseQueryTooLong { len: 6, max: 5 }
    );
    assert_eq!(
        search::parse("shoes", ParseOptions::default().max_length(513)).unwrap_err(),
        ValidationError::InvalidParseMaxLength(513)
    );
    assert_eq!(
        search::parse("shoes", ParseOptions::default().max_length(0)).unwrap_err(),
        ValidationError::InvalidParseMaxLength(0)
    );

    // Fuzzy edit distance bounds (0..=2)
    assert_eq!(
        search::fuzzy("shose", 3).unwrap_err(),
        ValidationError::InvalidFuzzyDistance(3)
    );
    assert_eq!(
        search::match_query("shose", MatchOptions::default().distance(3)).unwrap_err(),
        ValidationError::InvalidFuzzyDistance(3)
    );
    assert_eq!(
        search::fuzzy_term("shose", FuzzyTermOptions::default().distance(3)).unwrap_err(),
        ValidationError::InvalidFuzzyDistance(3)
    );

    // Boost & const bounds
    assert!(search::boost("shoes", 0.0).is_ok());
    assert!(search::boost("shoes", -1.0).is_ok());
    assert!(search::boost("shoes", -2048.0).is_ok());
    assert!(search::boost("shoes", 2048.0).is_ok());
    assert!(matches!(
        search::boost("shoes", 2048.1),
        Err(ValidationError::InvalidBoostFactor(_))
    ));
    assert!(matches!(
        search::boost("shoes", -2048.1),
        Err(ValidationError::InvalidBoostFactor(_))
    ));
    assert!(matches!(
        search::boost("shoes", f32::NAN),
        Err(ValidationError::InvalidBoostFactor(_))
    ));
    assert!(search::const_score("shoes", 0.0).is_ok());
    assert!(matches!(
        search::const_score("shoes", -0.5),
        Err(ValidationError::InvalidConstScore(_))
    ));
    assert!(matches!(
        search::const_score("shoes", f32::INFINITY),
        Err(ValidationError::InvalidConstScore(_))
    ));

    // Alias allowlist
    assert!(matches!(
        search::alias(MockItems::Description, "bad-alias"),
        Err(ValidationError::InvalidAlias(_))
    ));
    assert!(matches!(
        search::alias(MockItems::Description, "1starts_with_digit"),
        Err(ValidationError::InvalidAlias(_))
    ));
    assert!(matches!(
        search::alias(MockItems::Description, "a'; DROP TABLE x; --"),
        Err(ValidationError::InvalidAlias(_))
    ));

    // Empty regex / phrase_prefix / prox_array
    assert_eq!(
        search::regex("").unwrap_err(),
        ValidationError::EmptyRegexPattern
    );
    assert_eq!(
        search::regex_phrase(Vec::<String>::new(), RegexPhraseOptions::default()).unwrap_err(),
        ValidationError::EmptyRegexPhrase
    );
    assert_eq!(
        search::regex_phrase(["ru.*", ""], RegexPhraseOptions::default()).unwrap_err(),
        ValidationError::EmptyRegexPattern
    );
    assert_eq!(
        search::phrase_prefix(Vec::<String>::new(), None).unwrap_err(),
        ValidationError::EmptyPhrasePrefix
    );
    assert_eq!(
        search::match_query("   ", MatchOptions::default()).unwrap_err(),
        ValidationError::EmptyQueryValue
    );
    assert_eq!(
        search::match_disjunction("").unwrap_err(),
        ValidationError::EmptyQueryValue
    );
    assert_eq!(
        search::phrase("", None).unwrap_err(),
        ValidationError::EmptyQueryValue
    );
    assert_eq!(
        search::phrase_array(Vec::<String>::new()).unwrap_err(),
        ValidationError::EmptyTokenArray("pdb.phrase_array")
    );
    assert_eq!(
        search::fuzzy_term(" ", FuzzyTermOptions::default()).unwrap_err(),
        ValidationError::EmptyQueryValue
    );
    assert_eq!(
        search::expand_subquery("  ", ShopSynonyms::Rule, ShopSynonyms::Table).unwrap_err(),
        ValidationError::EmptyQueryValue
    );
    assert!(matches!(
        BoundRange::date(
            RangeLimit::Inclusive("2026-02-29"),
            RangeLimit::Inclusive("2026-03-01")
        ),
        Err(ValidationError::InvalidRange(_))
    ));
    assert!(matches!(
        BoundRange::int4(RangeLimit::Exclusive(5), RangeLimit::Inclusive(5)),
        Err(ValidationError::InvalidRange(_))
    ));
    assert_eq!(
        BoundRange::numeric_decimal(RangeLimit::Inclusive("1.50"), RangeLimit::Exclusive("2.0"))
            .unwrap()
            .literal(),
        "[1.50,2.0)"
    );
    assert!(
        BoundRange::date(
            RangeLimit::Inclusive("2024-02-29"),
            RangeLimit::Inclusive("2024-03-01")
        )
        .is_ok()
    );
    assert!(
        BoundRange::timestamp(
            RangeLimit::Inclusive("2026-01-01 00:00:00"),
            RangeLimit::Inclusive("2026-01-01T01:00:00")
        )
        .is_ok()
    );
    assert!(
        BoundRange::timestamptz(
            RangeLimit::Inclusive("2026-01-01 00:00:00+00"),
            RangeLimit::Inclusive("2026-01-01 03:00:00+02:00")
        )
        .is_ok()
    );
    assert_eq!(
        search::phrase_prefix(["running", "sh"], Some(0)).unwrap_err(),
        ValidationError::InvalidMaxExpansion {
            option: "max_expansion",
            value: 0,
        }
    );
    assert_eq!(
        search::regex_phrase(
            ["ru.*", "shoes"],
            RegexPhraseOptions::default().max_expansions(0)
        )
        .unwrap_err(),
        ValidationError::InvalidMaxExpansion {
            option: "max_expansions",
            value: 0,
        }
    );
    let too_long = "a".repeat(MAX_REGEX_PATTERN_LEN + 1);
    assert_eq!(
        search::regex(&too_long).unwrap_err(),
        ValidationError::RegexPatternTooLong {
            len: MAX_REGEX_PATTERN_LEN + 1,
            max: MAX_REGEX_PATTERN_LEN,
        }
    );
    assert_eq!(
        prox_regex("", None).unwrap_err(),
        ValidationError::EmptyRegexPattern
    );
    assert_eq!(
        prox_regex("run.*", Some(0)).unwrap_err(),
        ValidationError::InvalidMaxExpansion {
            option: "max_expansions",
            value: 0,
        }
    );
    assert!(matches!(
        BoundRange::int4(RangeLimit::Inclusive(9), RangeLimit::Inclusive(3)),
        Err(ValidationError::InvalidRange(_))
    ));
    assert!(matches!(
        search::match_query(
            "running",
            MatchOptions::default().tokenizer(Tokenizer::simple(
                SimpleOptions::default().alias("description_en")
            )),
        ),
        Err(ValidationError::InvalidOptionValue {
            option: "match_tokenizer",
            ..
        })
    ));
    assert_eq!(
        prox_array(Vec::<ProximityExpr>::new()).unwrap_err(),
        ValidationError::EmptyProximityArray
    );
    assert_eq!(
        ProximityExpr::term("").unwrap_err(),
        ValidationError::EmptyQueryValue
    );
    assert_eq!(
        ProximityExpr::term("   ").unwrap_err(),
        ValidationError::EmptyQueryValue
    );
    assert_eq!(
        prox_term(" ").unwrap_err(),
        ValidationError::EmptyQueryValue
    );

    // more_like_this JSON field rejection & option bounds
    assert_eq!(
        search::more_like_this_id(
            1_i32,
            MoreLikeThisOptions::default().fields(["metadata.color"])
        )
        .unwrap_err(),
        ValidationError::InvalidMoreLikeThisJsonField("metadata.color".to_string())
    );
    assert_eq!(
        search::more_like_this_id(
            1_i32,
            MoreLikeThisOptions::default().fields(["metadata->>'color'"]),
        )
        .unwrap_err(),
        ValidationError::InvalidMoreLikeThisJsonField("metadata->>'color'".to_string())
    );
    assert_eq!(
        search::more_like_this_doc(
            &serde_json::json!(["not", "an", "object"]),
            MoreLikeThisOptions::default()
        )
        .unwrap_err(),
        ValidationError::InvalidMoreLikeThisDocument
    );
    assert_eq!(
        search::more_like_this_doc(
            &serde_json::json!({"description": "running shoes"}),
            MoreLikeThisOptions::default().fields(["description"]),
        )
        .unwrap_err(),
        ValidationError::MoreLikeThisDocumentRejectsFields
    );
    assert!(matches!(
        search::more_like_this_id(
            1_i32,
            MoreLikeThisOptions::default()
                .min_doc_frequency(10)
                .max_doc_frequency(5),
        ),
        Err(ValidationError::InvalidMoreLikeThisOption {
            option: "min_doc_frequency",
            ..
        })
    ));
    assert!(matches!(
        search::more_like_this_id(
            1_i32,
            MoreLikeThisOptions::default()
                .min_word_length(10)
                .max_word_length(4),
        ),
        Err(ValidationError::InvalidMoreLikeThisOption {
            option: "min_word_length",
            ..
        })
    ));
}

#[derive(serde::Deserialize)]
struct ApiJson5 {
    operators: BTreeMap<String, String>,
    functions: BTreeMap<String, String>,
    types: BTreeMap<String, String>,
}

#[test]
fn vendored_api_json5_phase2_parity() {
    let raw = include_str!("../api.json5");
    let api: ApiJson5 = json5::from_str(raw).expect("valid vendored api.json5");

    let expected_ops = [
        ("OP_SEARCH", OP_SEARCH),
        ("OP_AND", OP_AND),
        ("OP_OR", OP_OR),
        ("OP_PHRASE", OP_PHRASE),
        ("OP_PROXIMITY", OP_PROXIMITY),
        ("OP_PROXIMITY_ORD", OP_PROXIMITY_ORD),
        ("OP_TERM", OP_TERM),
    ];
    for (key, value) in expected_ops {
        assert_eq!(api.operators.get(key).map(String::as_str), Some(value));
    }

    let expected_fns = [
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
    ];
    for (key, value) in expected_fns {
        assert_eq!(api.functions.get(key).map(String::as_str), Some(value));
    }

    let expected_types = [
        ("PDB_TYPE_BOOST", PDB_TYPE_BOOST),
        ("PDB_TYPE_CONST", PDB_TYPE_CONST),
        ("PDB_TYPE_FUZZY", PDB_TYPE_FUZZY),
        ("PDB_TYPE_SLOP", PDB_TYPE_SLOP),
        ("PDB_TYPE_QUERY", PDB_TYPE_QUERY),
    ];
    for (key, value) in expected_types {
        assert_eq!(api.types.get(key).map(String::as_str), Some(value));
    }
}

#[test]
fn match_tokenizer_json_uses_paradedb_v1_names() {
    assert_eq!(
        Tokenizer::simple(SimpleOptions::default().stemmer("english"))
            .to_match_json()
            .unwrap(),
        serde_json::json!({"type": "default", "stemmer": "English"})
    );
    assert_eq!(
        Tokenizer::literal(LiteralOptions::default())
            .to_match_json()
            .unwrap()["type"],
        "keyword"
    );
    assert_eq!(
        Tokenizer::unicode_words(UnicodeWordsOptions::default())
            .to_match_json()
            .unwrap(),
        serde_json::json!({"type": "unicode_words", "remove_emojis": false})
    );
    assert_eq!(
        Tokenizer::ngram_with(2, 3, NgramOptions::default())
            .to_match_json()
            .unwrap(),
        serde_json::json!({
            "type": "ngram",
            "min_gram": 2,
            "max_gram": 3,
            "prefix_only": false
        })
    );
    assert_eq!(
        Tokenizer::lindera(LinderaLanguage::Japanese, LinderaOptions::default())
            .to_match_json()
            .unwrap()["type"],
        "japanese_lindera"
    );
    assert_eq!(
        Tokenizer::jieba(JiebaOptions::default().chinese_convert(ChineseConvert::T2s))
            .to_match_json()
            .unwrap()["chinese_convert"],
        "T2S"
    );
    assert!(matches!(
        Tokenizer::simple(SimpleOptions::default().alias("description_en")).to_match_json(),
        Err(ValidationError::InvalidOptionValue {
            option: "match_tokenizer",
            ..
        })
    ));
    assert!(matches!(
        Tokenizer::lindera(
            LinderaLanguage::Japanese,
            LinderaOptions::default().nfkc(true)
        )
        .to_match_json(),
        Err(ValidationError::InvalidOptionValue {
            option: "lindera",
            ..
        })
    ));
}

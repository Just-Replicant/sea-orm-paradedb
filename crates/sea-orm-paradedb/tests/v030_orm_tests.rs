use sea_orm::{DbBackend, EntityTrait, FromQueryResult, QueryTrait, entity::prelude::*};
use sea_orm_paradedb::agg::Agg;
use sea_orm_paradedb::diagnostics::ExplainPlan;
use sea_orm_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
use sea_orm_paradedb::join::JoinType;
use sea_orm_paradedb::page::{
    DEFAULT_MAX_TOP_K_OFFSET, SearchAfter, SearchAfterKey, SortDirection,
};
use sea_orm_paradedb::prelude::*;
use sea_orm_paradedb::search::{AutocompleteOptions, MultiMatchOptions, ScoreVisibility};
use sea_orm_paradedb::session::recall_at_k;
use sea_orm_paradedb::tokenizer::{LiteralOptions, SimpleOptions, Tokenizer};
use sea_orm_paradedb::types::{PdbVector, pdb_vector_column_type};
use sea_query::{Alias, Expr, ExprTrait};

mod mock_items {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "mock_items")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i32,
        pub description: String,
        pub category: String,
        pub rating: i32,
        pub in_stock: bool,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Debug, ParadeDbIndex)]
#[paradedb_index(name = "mock_items_search_idx", table = "mock_items")]
#[allow(dead_code)]
struct DerivedMockItemsIndex {
    #[paradedb(key)]
    id: i32,
    #[paradedb(tokenizer = "simple(stemmer=english)")]
    description: String,
    #[paradedb(literal)]
    category: String,
}

#[derive(Debug, ParadeDbEntity)]
#[allow(dead_code)]
struct DerivedMockItemsEntity {
    #[paradedb(key)]
    id: i32,
    #[paradedb(default_text)]
    description: String,
    #[paradedb(default_vector)]
    embedding: Vec<f32>,
}

#[derive(Clone, Debug, FromQueryResult, ParadeDbSearchResult)]
#[allow(dead_code)]
struct HybridFacetHit {
    id: i32,
    #[paradedb(rrf_score)]
    rrf_score: f64,
    #[paradedb(facet)]
    facets: serde_json::Value,
}

#[test]
fn derive_paradedb_index_matches_handwritten_mock_items_sql() {
    let handwritten = ParadeDbIndex::create("mock_items_search_idx")
        .on("mock_items")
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
        .build_sql()
        .unwrap();

    let derived = DerivedMockItemsIndex::paradedb_index_sql().unwrap();
    assert_eq!(derived, handwritten);
}

#[test]
fn derive_entity_and_search_result_v030_attributes() {
    assert_eq!(DerivedMockItemsEntity::KEY_COLUMN, "id");
    assert_eq!(
        DerivedMockItemsEntity::DEFAULT_TEXT_COLUMN,
        Some("description")
    );
    assert_eq!(
        DerivedMockItemsEntity::DEFAULT_VECTOR_COLUMN,
        Some("embedding")
    );
    assert_eq!(HybridFacetHit::pdb_rrf_score_alias(), Some("rrf_score"));
    assert_eq!(HybridFacetHit::pdb_facet_alias(), Some("facets"));
}

#[test]
fn pdb_vector_roundtrip_and_dimension_validation() {
    let v = PdbVector::new_checked(vec![0.1, 0.2, 0.3], 3).unwrap();
    assert_eq!(v.to_literal().unwrap(), "[0.1,0.2,0.3]");
    assert_eq!(PdbVector::parse_literal("[0.1, 0.2, 0.3]").unwrap(), v);
    assert!(PdbVector::new_checked(vec![0.1, 0.2], 3).is_err());
    assert!(v.ensure_dimensions(4).is_err());
    let col_ty = pdb_vector_column_type(3).unwrap();
    assert!(format!("{col_ty:?}").contains("pdb.vector(3)"));
}

#[test]
fn checked_find_score_visibility_offset_cap_partial_and_joins() {
    // ScoreVisibility::Omit refused
    let omitted = mock_items::Entity::find()
        .filter(mock_items::Column::Description.pdb_match_any("shoes"))
        .pdb_select_score(mock_items::Column::Id, "score", ScoreVisibility::Omit);
    assert!(matches!(
        omitted,
        Err(ValidationError::ScoreOmittedByVisibility)
    ));

    // OFFSET cap enforced
    let too_deep = mock_items::Entity::find().pdb_offset_checked(DEFAULT_MAX_TOP_K_OFFSET + 1);
    assert!(matches!(
        too_deep,
        Err(ValidationError::OffsetExceedsCap { .. })
    ));

    // find_checked + partial index predicate + keyset SearchAfter + multi_match + autocomplete
    let idx = ParadeDbIndex::create("idx")
        .on("mock_items")
        .key("id")
        .and_where(Expr::col(Alias::new("in_stock")).eq(true));
    let partial = idx.partial_predicate().unwrap();

    let after = SearchAfter::new()
        .key(
            Expr::col(Alias::new("rating")),
            SortDirection::Desc,
            SearchAfterKey::Int(4),
        )
        .key(
            Expr::col(Alias::new("id")),
            SortDirection::Asc,
            SearchAfterKey::Int(10),
        );

    let checked = mock_items::Entity::find_checked()
        .map(|s| s.pdb_partial(&partial))
        .try_map(|s| {
            s.pdb_multi_match(
                [
                    mock_items::Column::Description,
                    mock_items::Column::Category,
                ],
                "running shoes",
                MultiMatchOptions::default(),
            )
        })
        .unwrap()
        .try_map(|s| s.pdb_search_after(&after))
        .unwrap()
        .try_map(|s| {
            s.pdb_order_by_score_desc_with_tiebreak(
                mock_items::Column::Id,
                mock_items::Column::Id,
                10,
            )
        })
        .unwrap();

    let sql = checked.into_select().build(DbBackend::Postgres).sql;
    assert!(sql.contains("in_stock"));
    assert!(sql.contains("LIMIT"));
    assert!(sql.contains(" OR "));

    // Autocomplete & filters agg & joins
    let ac_sql = mock_items::Entity::find()
        .pdb_autocomplete(
            mock_items::Column::Description,
            "runn",
            AutocompleteOptions::default(),
        )
        .unwrap()
        .build(DbBackend::Postgres)
        .sql;
    assert!(ac_sql.contains("pdb.phrase_prefix"));

    let filters =
        Agg::filters([("f1", mock_items::Column::Category.pdb_term("footwear"))]).unwrap();
    let f_sql = mock_items::Entity::find()
        .pdb_filters_agg(&filters)
        .unwrap()
        .build(DbBackend::Postgres)
        .sql;
    assert!(f_sql.contains("FILTER (WHERE"));

    let join_sql = mock_items::Entity::find()
        .pdb_join(
            JoinType::Left,
            Alias::new("orders"),
            Expr::cust("mock_items.id = orders.item_id"),
            10,
        )
        .unwrap()
        .build(DbBackend::Postgres)
        .sql;
    assert!(join_sql.contains("LEFT JOIN"));
    assert!(join_sql.contains("LIMIT"));
}

#[test]
fn explain_distinct_by_citus_and_recall_at_k() {
    let plan = ExplainPlan {
        lines: [
            "Custom Scan (ParadeDB Aggregate Scan)",
            "  distinct_by=document_id",
            "  Vector Search:",
            "    Segments: 2",
            "    Clusters Probed: 8",
            "    Rows Scored: 120",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    };
    assert!(plan.assert_distinct_by("document_id").is_ok());
    assert_eq!(plan.vector_metrics().clusters_probed, Some(8));

    let citus_plan = ExplainPlan {
        lines: [
            "Custom Scan (Citus Adaptive)",
            "  -> Custom Scan (ParadeDB Base Scan)",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
    };
    assert!(citus_plan.assert_citus_paradedb().is_ok());

    assert!((recall_at_k(&[1, 2, 3, 4, 5], &[1, 2, 3, 9, 5], 5) - 0.8).abs() < 1e-9);
}

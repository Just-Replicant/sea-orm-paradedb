#![cfg(feature = "sea-query-1")]

use insta::assert_snapshot;
use sea_query::{Alias, Expr, ExprTrait, Iden};
use sea_query_paradedb::ValidationError;
use sea_query_paradedb::indexing::{
    ParadeDbField, ParadeDbIndex, Quantization, VectorField, VectorMetric, pdb_vector_type,
};
use sea_query_paradedb::synonym::{SynonymIndexCreateStatement, SynonymTableCreateStatement};
use sea_query_paradedb::tokenizer::{
    ChineseCompatibleOptions, EdgeNgramOptions, FieldOptions, IcuOptions, JiebaOptions,
    LinderaLanguage, LinderaOptions, LiteralNormalizedOptions, LiteralOptions, NgramOptions,
    PDB_TYPE_TOKENIZER_ALIAS, PDB_TYPE_TOKENIZER_CHINESE_COMPATIBLE, PDB_TYPE_TOKENIZER_EDGE_NGRAM,
    PDB_TYPE_TOKENIZER_ICU, PDB_TYPE_TOKENIZER_JIEBA, PDB_TYPE_TOKENIZER_LINDERA,
    PDB_TYPE_TOKENIZER_LITERAL, PDB_TYPE_TOKENIZER_LITERAL_NORMALIZED, PDB_TYPE_TOKENIZER_NGRAM,
    PDB_TYPE_TOKENIZER_REGEX, PDB_TYPE_TOKENIZER_SIMPLE, PDB_TYPE_TOKENIZER_SOURCE_CODE,
    PDB_TYPE_TOKENIZER_UNICODE_WORDS, PDB_TYPE_TOKENIZER_WHITESPACE, RecordOption,
    RegexPatternOptions, SimpleOptions, SourceCodeOptions, TokenChar, TokenFilters, Tokenizer,
    UnicodeWordsOptions, WhitespaceOptions,
};
use std::collections::BTreeMap;

#[derive(Iden)]
enum MockItems {
    Table,
    Id,
    Description,
    Category,
    Rating,
    Metadata,
    Tags,
    Embedding,
    DeletedAt,
    TenantId,
}

#[test]
fn all_13_tokenizers_render_expected_sql() {
    assert_snapshot!(
        Tokenizer::unicode_words(UnicodeWordsOptions::default()).to_sql_cast().unwrap(),
        @"pdb.unicode_words"
    );
    assert_snapshot!(
        Tokenizer::simple(SimpleOptions::default().stemmer("english").ascii_folding(true)).to_sql_cast().unwrap(),
        @"pdb.simple('stemmer=english', 'ascii_folding=true')"
    );
    assert_snapshot!(
        Tokenizer::icu(IcuOptions::default().lowercase(false)).to_sql_cast().unwrap(),
        @"pdb.icu('lowercase=false')"
    );
    assert_snapshot!(
        Tokenizer::chinese_compatible(ChineseCompatibleOptions::default()).to_sql_cast().unwrap(),
        @"pdb.chinese_compatible"
    );
    assert_snapshot!(
        Tokenizer::jieba(JiebaOptions::default().search_mode(false)).to_sql_cast().unwrap(),
        @"pdb.jieba('search_mode=false')"
    );
    assert_snapshot!(
        Tokenizer::lindera(LinderaLanguage::Chinese, LinderaOptions::default()).to_sql_cast().unwrap(),
        @"pdb.lindera(chinese)"
    );
    assert_snapshot!(
        Tokenizer::lindera(LinderaLanguage::Korean, LinderaOptions::default()).to_sql_cast().unwrap(),
        @"pdb.lindera(korean)"
    );
    assert_snapshot!(
        Tokenizer::lindera(LinderaLanguage::Japanese, LinderaOptions::default().alias("jp_desc")).to_sql_cast().unwrap(),
        @"pdb.lindera(japanese, 'alias=jp_desc')"
    );
    assert_snapshot!(
        Tokenizer::literal(LiteralOptions::default()).to_sql_cast().unwrap(),
        @"pdb.literal"
    );
    assert_snapshot!(
        Tokenizer::literal_normalized(LiteralNormalizedOptions::default().trim(true).lowercase(true)).to_sql_cast().unwrap(),
        @"pdb.literal_normalized('lowercase=true', 'trim=true')"
    );
    assert_snapshot!(
        Tokenizer::ngram_with(
            3,
            3,
            NgramOptions::default().prefix_only(true).positions(true),
        )
        .to_sql_cast()
        .unwrap(),
        @"pdb.ngram(3, 3, 'prefix_only=true', 'positions=true')"
    );
    assert_snapshot!(
        Tokenizer::edge_ngram_with(
            2,
            5,
            EdgeNgramOptions::default().token_chars([TokenChar::Letter, TokenChar::Digit, TokenChar::Punctuation]),
        )
        .to_sql_cast()
        .unwrap(),
        @"pdb.edge_ngram(2, 5, 'token_chars=letter,digit,punctuation')"
    );
    assert_snapshot!(
        Tokenizer::regex_pattern_with(
            r"(?i)\bh\w*",
            RegexPatternOptions::default().alias("h_words"),
        )
        .to_sql_cast()
        .unwrap(),
        @r"pdb.regex_pattern('(?i)\bh\w*', 'alias=h_words')"
    );
    assert_snapshot!(
        Tokenizer::source_code(SourceCodeOptions::default()).to_sql_cast().unwrap(),
        @"pdb.source_code"
    );
    assert_snapshot!(
        Tokenizer::whitespace(WhitespaceOptions::default()).to_sql_cast().unwrap(),
        @"pdb.whitespace"
    );
}

#[test]
fn all_token_filters_and_field_options_render_expected_sql() {
    let tok = Tokenizer::unicode_words(
        UnicodeWordsOptions::default()
            .lowercase(true)
            .stemmer("english")
            .ascii_folding(true)
            .stopwords_languages(["English", "French"])
            .alphanumeric_only(true)
            .token_length(Some(2), Some(32))
            .trim(true)
            .k1(0.9)
            .b(0.3)
            .pnorms(true)
            .bitmap_postings(false)
            .record(RecordOption::Freq)
            .columnar(true)
            .alias("rich_desc")
            .expand_dots(false),
    );
    assert_snapshot!(
        tok.to_sql_cast().unwrap(),
        @"pdb.unicode_words('lowercase=true', 'stemmer=english', 'ascii_folding=true', 'stopwords_language=English,French', 'alpha_num_only=true', 'remove_short=2', 'remove_long=32', 'trim=true', 'k1=0.9', 'b=0.3', 'pnorms=true', 'bitmap_postings=false', 'record=freq', 'columnar=true', 'alias=rich_desc', 'expand_dots=false')"
    );
}

#[test]
fn reference_migration_index_snapshot() {
    let idx = ParadeDbIndex::create("search_idx")
        .on(MockItems::Table)
        .if_not_exists()
        .key(MockItems::Id)
        .field(
            ParadeDbField::col(MockItems::Description).with_tokenizer(Tokenizer::simple(
                SimpleOptions::default()
                    .stemmer("english")
                    .k1(0.9)
                    .b(0.3)
                    .pnorms(true),
            )),
        )
        .field(
            ParadeDbField::col(MockItems::Description).with_tokenizer(Tokenizer::simple(
                SimpleOptions::default().alias("description_simple"),
            )),
        )
        .field(
            ParadeDbField::col(MockItems::Category)
                .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
        )
        .field(ParadeDbField::col(MockItems::Rating))
        .field(
            ParadeDbField::col(MockItems::Metadata).with_tokenizer(Tokenizer::unicode_words(
                UnicodeWordsOptions::default().columnar(true),
            )),
        )
        .field(
            ParadeDbField::json_text(MockItems::Metadata, "color").with_tokenizer(
                Tokenizer::ngram_with(2, 3, NgramOptions::default().alias("metadata_color_ngram")),
            ),
        )
        .field(
            ParadeDbField::json_text(MockItems::Metadata, "color").with_tokenizer(
                Tokenizer::literal(LiteralOptions::default().alias("metadata_color")),
            ),
        )
        .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
        .target_segment_count(16);

    assert_snapshot!(
        idx.build_sql().unwrap(),
        @r#"CREATE INDEX IF NOT EXISTS "search_idx" ON "mock_items" USING paradedb ("id", ("description"::pdb.simple('stemmer=english', 'k1=0.9', 'b=0.3', 'pnorms=true')), ("description"::pdb.simple('alias=description_simple')), ("category"::pdb.literal), "rating", ("metadata"::pdb.unicode_words('columnar=true')), (("metadata"->>'color')::pdb.ngram(2, 3, 'alias=metadata_color_ngram')), (("metadata"->>'color')::pdb.literal('alias=metadata_color')), "embedding" pdb.vector_cosine_ops) WITH (target_segment_count = 16)"#
    );
}

#[test]
fn advanced_fields_and_full_with_options_snapshot() {
    let idx = ParadeDbIndex::create("advanced_idx")
        .on((Alias::new("app"), MockItems::Table))
        .concurrently()
        .key(MockItems::Id)
        .field(ParadeDbField::array(MockItems::Tags))
        .field(
            ParadeDbField::json_path_text(MockItems::Metadata, ["specs", "finish"]).with_tokenizer(
                Tokenizer::literal(LiteralOptions::default().alias("finish")),
            ),
        )
        .field(
            ParadeDbField::expr(Expr::cust(r#"lower("category")"#)).with_tokenizer(
                Tokenizer::literal(LiteralOptions::default().alias("cat_lower")),
            ),
        )
        .field(ParadeDbField::composite(
            [
                MockItems::Description,
                MockItems::Category,
                MockItems::Rating,
            ],
            Alias::new("item_fields"),
        ))
        .vector(VectorField::pgvector_col(
            MockItems::Embedding,
            VectorMetric::L2,
        ))
        .unpartitioned()
        .target_segment_count(8)
        .search_tokenizer(Tokenizer::simple(
            SimpleOptions::default().stemmer("english"),
        ))
        .training_sample_ratio(0.32)
        .target_leaf_size(400)
        .quantization(Quantization::layers([1, 1]))
        .vector_router_quantization(true)
        .replication(2)
        .layer_sizes("0")
        .background_layer_sizes("100KB, 1MB, 10MB")
        .mutable_segment_rows(2000)
        .and_where(Expr::col(MockItems::DeletedAt).is_null())
        .and_where(Expr::col(MockItems::TenantId).eq(42));

    assert!(idx.where_condition().is_some());

    assert_snapshot!(
        idx.build_sql().unwrap(),
        @r#"CREATE INDEX CONCURRENTLY "advanced_idx" ON "app"."mock_items" USING paradedb ("id", "tags", (("metadata"->'specs'->>'finish')::pdb.literal('alias=finish')), ((lower("category"))::pdb.literal('alias=cat_lower')), (ROW("description", "category", "rating")::"item_fields"), "embedding" vector_l2_ops) WITH (partition_by = '', target_segment_count = 8, search_tokenizer = 'simple(stemmer=english)', training_sample_ratio = 0.32, target_leaf_size = 400, quantization = '[1,1]', vector_router_quantization = true, replication = 2, layer_sizes = '0', background_layer_sizes = '100KB, 1MB, 10MB', mutable_segment_rows = 2000) WHERE "deleted_at" IS NULL AND "tenant_id" = 42"#
    );
}

#[test]
fn drop_alter_reindex_extension_and_synonym_ddl_snapshots() {
    assert_snapshot!(
        ParadeDbIndex::drop("search_idx").concurrently().if_exists().cascade().build_sql().unwrap(),
        @r#"DROP INDEX CONCURRENTLY IF EXISTS "search_idx" CASCADE"#
    );
    assert_snapshot!(
        ParadeDbIndex::alter("search_idx")
            .if_exists()
            .replication(1)
            .quantization(Quantization::disabled())
            .vector_router_quantization(false)
            .build_sql()
            .unwrap(),
        @r#"ALTER INDEX IF EXISTS "search_idx" SET (quantization = 0, vector_router_quantization = false, replication = 1)"#
    );
    assert_snapshot!(
        ParadeDbIndex::alter("search_idx").reset("layer_sizes").reset("replication").build_sql().unwrap(),
        @r#"ALTER INDEX "search_idx" RESET (layer_sizes, replication)"#
    );
    assert_snapshot!(
        ParadeDbIndex::reindex("search_idx").build_sql().unwrap(),
        @r#"REINDEX INDEX "search_idx""#
    );
    assert_snapshot!(
        ParadeDbIndex::reindex("search_idx").schema(Alias::new("public")).concurrently().build_sql().unwrap(),
        @r#"REINDEX INDEX CONCURRENTLY "public"."search_idx""#
    );
    assert_snapshot!(
        ParadeDbIndex::create_extension().build_sql(),
        @"CREATE EXTENSION IF NOT EXISTS pg_search"
    );
    assert_snapshot!(
        ParadeDbIndex::create_extension().if_not_exists(false).schema(Alias::new("extensions")).build_sql(),
        @r#"CREATE EXTENSION pg_search WITH SCHEMA "extensions""#
    );
    assert_snapshot!(
        SynonymTableCreateStatement::new(Alias::new("shop_synonyms")).if_not_exists().build_sql().unwrap(),
        @r#"CREATE TABLE IF NOT EXISTS "shop_synonyms" ("id" SERIAL PRIMARY KEY, "rule" pdb.synonym_rule NOT NULL)"#
    );
    assert_snapshot!(
        SynonymIndexCreateStatement::new("shop_synonyms_idx", Alias::new("shop_synonyms"))
            .build_sql()
            .unwrap(),
        @r#"CREATE INDEX "shop_synonyms_idx" ON "shop_synonyms" USING paradedb ("rule")"#
    );
    assert_snapshot!(
        SynonymIndexCreateStatement::new("shop_synonyms_en_idx", Alias::new("shop_synonyms"))
            .concurrently()
            .if_not_exists()
            .with_tokenizer(Tokenizer::simple(SimpleOptions::default().stemmer("english")))
            .build_sql()
            .unwrap(),
        @r#"CREATE INDEX CONCURRENTLY IF NOT EXISTS "shop_synonyms_en_idx" ON "shop_synonyms" USING paradedb (("rule"::pdb.simple('stemmer=english')))"#
    );
    assert_snapshot!(
        sea_query_paradedb::synonym::SynonymTableDropStatement::new(Alias::new("shop_synonyms"))
            .if_exists()
            .build_sql(),
        @r#"DROP TABLE IF EXISTS "shop_synonyms""#
    );
}

#[test]
fn validation_errors_are_enforced() {
    assert_eq!(
        Tokenizer::from_name(
            "does_not_exist",
            TokenFilters::default(),
            FieldOptions::default()
        ),
        Err(ValidationError::UnknownTokenizer("does_not_exist".into()))
    );

    let filters = TokenFilters {
        stemmer: Some("english".into()),
        ..Default::default()
    };
    assert_eq!(
        Tokenizer::from_name("literal", filters, FieldOptions::default()),
        Err(ValidationError::LiteralRejectsTokenFilters)
    );

    assert!(matches!(
        Tokenizer::simple(SimpleOptions::default().k1(-0.1)).validate(),
        Err(ValidationError::InvalidK1(_))
    ));
    assert!(matches!(
        Tokenizer::simple(SimpleOptions::default().k1(100.1)).validate(),
        Err(ValidationError::InvalidK1(_))
    ));
    assert!(matches!(
        Tokenizer::simple(SimpleOptions::default().b(1.1)).validate(),
        Err(ValidationError::InvalidB(_))
    ));
    assert!(matches!(
        Tokenizer::ngram(0, 3).validate(),
        Err(ValidationError::InvalidNgramBounds { min: 0, max: 3 })
    ));
    assert!(matches!(
        Tokenizer::edge_ngram(4, 2).validate(),
        Err(ValidationError::InvalidNgramBounds { min: 4, max: 2 })
    ));
    assert_eq!(
        Tokenizer::regex_pattern("").validate(),
        Err(ValidationError::EmptyRegexPattern)
    );
    assert!(matches!(
        Tokenizer::simple(SimpleOptions::default().alias("1bad")).validate(),
        Err(ValidationError::InvalidAlias(_))
    ));
    assert!(matches!(
        Tokenizer::simple(SimpleOptions::default().alias("bad;drop")).validate(),
        Err(ValidationError::InvalidAlias(_))
    ));
    assert!(matches!(
        Tokenizer::simple(SimpleOptions::default().token_length(Some(10), Some(5))).validate(),
        Err(ValidationError::InvalidTokenLength { .. })
    ));

    // Multiple vector columns rejected
    let multi_vec = ParadeDbIndex::create("bad_vec")
        .on(MockItems::Table)
        .key(MockItems::Id)
        .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
        .vector(VectorField::col(MockItems::Embedding, VectorMetric::L2));
    assert_eq!(
        multi_vec.build_sql(),
        Err(ValidationError::MultipleVectorFields)
    );

    // Vector dimensions
    assert_eq!(pdb_vector_type(1536).unwrap(), "pdb.vector(1536)");
    assert_eq!(
        pdb_vector_type(0),
        Err(ValidationError::InvalidVectorDimensions(0))
    );
    assert_eq!(
        pdb_vector_type(16_001),
        Err(ValidationError::InvalidVectorDimensions(16_001))
    );

    // Replication & quantization validation
    assert_eq!(
        ParadeDbIndex::create("idx")
            .on(MockItems::Table)
            .key(MockItems::Id)
            .replication(3)
            .build_sql(),
        Err(ValidationError::InvalidReplication(3))
    );
    assert!(matches!(
        Quantization::layers([]).validate(),
        Err(ValidationError::InvalidQuantization { .. })
    ));
    assert!(matches!(
        Quantization::layers([1, 1, 1, 1]).validate(),
        Err(ValidationError::InvalidQuantization { .. })
    ));
    assert!(matches!(
        Quantization::layers([1, 5]).validate(),
        Err(ValidationError::InvalidQuantization { .. })
    ));
    assert!(matches!(
        ParadeDbIndex::create("idx")
            .on(MockItems::Table)
            .key(MockItems::Id)
            .training_sample_ratio(1.5)
            .build_sql(),
        Err(ValidationError::InvalidTrainingSampleRatio(_))
    ));
    assert_eq!(
        ParadeDbIndex::create("idx")
            .on(MockItems::Table)
            .key(MockItems::Id)
            .target_segment_count(0)
            .build_sql(),
        Err(ValidationError::InvalidTargetSegmentCount(0))
    );
    assert_eq!(
        ParadeDbIndex::alter("idx").build_sql(),
        Err(ValidationError::EmptyAlterOptions)
    );

    assert!(matches!(
        Tokenizer::simple(SimpleOptions::default().stemmer("klingon")).validate(),
        Err(ValidationError::InvalidOptionValue {
            option: "stemmer",
            ..
        })
    ));
    assert!(matches!(
        Tokenizer::ngram_with(2, 3, NgramOptions::default().positions(true)).validate(),
        Err(ValidationError::InvalidNgramPositions { min: 2, max: 3 })
    ));
    assert!(matches!(
        Tokenizer::lindera(
            LinderaLanguage::Chinese,
            LinderaOptions::default().reading_form(true)
        )
        .validate(),
        Err(ValidationError::InvalidOptionValue {
            option: "reading_form",
            ..
        })
    ));
    assert_eq!(
        ParadeDbIndex::create("idx")
            .on(MockItems::Table)
            .key(MockItems::Id)
            .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
            .partition_by([MockItems::TenantId])
            .build_sql(),
        Err(ValidationError::VectorScalarPartitionRequiresGuc)
    );
    assert!(
        ParadeDbIndex::create("idx")
            .on(MockItems::Table)
            .key(MockItems::Id)
            .vector(VectorField::col(MockItems::Embedding, VectorMetric::Cosine))
            .partition_by([MockItems::TenantId])
            .allow_scalar_partition()
            .build_sql()
            .is_ok()
    );
    assert!(matches!(
        ParadeDbIndex::create("idx")
            .on(MockItems::Table)
            .key(MockItems::Id)
            .layer_sizes("not-a-size")
            .build_sql(),
        Err(ValidationError::InvalidOptionValue {
            option: "layer_sizes",
            ..
        })
    ));
    assert_eq!(
        ParadeDbIndex::create("idx")
            .on(MockItems::Table)
            .key(MockItems::Id)
            .mutable_segment_rows(0)
            .build_sql(),
        Err(ValidationError::InvalidMutableSegmentRows(0))
    );
    assert!(!sea_query_paradedb::pg_search_version_meets_floor("0.28.0"));
    assert!(!sea_query_paradedb::pg_search_version_meets_floor("0.28.3"));
    assert!(sea_query_paradedb::pg_search_version_meets_floor("0.28.4"));
}

#[test]
fn tokenizer_specific_options_and_search_tokenizer_snapshots() {
    assert_snapshot!(
        Tokenizer::unicode_words(UnicodeWordsOptions::default().remove_emojis(true))
            .to_sql_cast()
            .unwrap(),
        @"pdb.unicode_words('remove_emojis=true')"
    );
    assert_snapshot!(
        Tokenizer::jieba(
            JiebaOptions::default()
                .search_mode(false)
                .chinese_convert(sea_query_paradedb::tokenizer::ChineseConvert::T2s)
        )
        .to_sql_cast()
        .unwrap(),
        @"pdb.jieba('search_mode=false', 'chinese_convert=t2s')"
    );
    assert_snapshot!(
        Tokenizer::chinese_compatible(
            ChineseCompatibleOptions::default()
                .chinese_convert(sea_query_paradedb::tokenizer::ChineseConvert::S2t)
        )
        .to_sql_cast()
        .unwrap(),
        @"pdb.chinese_compatible('chinese_convert=s2t')"
    );
    assert_snapshot!(
        Tokenizer::lindera(
            LinderaLanguage::Japanese,
            LinderaOptions::default()
                .keep_whitespace(true)
                .nfkc(true)
                .reading_form(true)
        )
        .to_sql_cast()
        .unwrap(),
        @"pdb.lindera(japanese, 'keep_whitespace=true', 'nfkc=true', 'reading_form=true')"
    );
    assert_snapshot!(
        Tokenizer::simple(SimpleOptions::default().stemmer("english"))
            .to_search_tokenizer_value()
            .unwrap(),
        @"simple(stemmer=english)"
    );
    assert_snapshot!(
        Tokenizer::unicode_words(
            UnicodeWordsOptions::default().stopwords_languages(["English", "French"])
        )
        .to_search_tokenizer_value()
        .unwrap(),
        @"unicode_words('stopwords_language=English,French')"
    );

    let idx = ParadeDbIndex::create("alias_idx")
        .on(MockItems::Table)
        .key(MockItems::Id)
        .field(ParadeDbField::expr_alias(
            Expr::cust(r#""rating" + 1"#),
            "rating_plus",
        ))
        .search_tokenizer(Tokenizer::simple(
            SimpleOptions::default().stemmer("english"),
        ));
    assert_snapshot!(
        idx.build_sql().unwrap(),
        @r#"CREATE INDEX "alias_idx" ON "mock_items" USING paradedb ("id", (("rating" + 1)::pdb.alias('rating_plus'))) WITH (search_tokenizer = 'simple(stemmer=english)')"#
    );

    let partitioned = ParadeDbIndex::create("tenant_idx")
        .on(MockItems::Table)
        .key(MockItems::Id)
        .field(ParadeDbField::col(MockItems::Description))
        .partition_by([MockItems::TenantId, MockItems::Rating]);
    assert_snapshot!(
        partitioned.build_sql().unwrap(),
        @r#"CREATE INDEX "tenant_idx" ON "mock_items" USING paradedb ("id", "description") WITH (partition_by = 'tenant_id, rating')"#
    );
}

#[test]
fn vendored_api_json5_tokenizer_parity() {
    #[derive(serde::Deserialize)]
    struct ApiSpec {
        operators: BTreeMap<String, String>,
        functions: BTreeMap<String, String>,
        types: BTreeMap<String, String>,
    }

    let raw = include_str!("../api.json5");
    let spec: ApiSpec = json5::from_str(raw).expect("valid api.json5");
    assert!(!spec.operators.is_empty());
    assert!(!spec.functions.is_empty());
    assert!(!spec.types.is_empty());
    assert_eq!(
        spec.types
            .keys()
            .filter(|key| key.starts_with("PDB_TYPE_TOKENIZER_"))
            .count(),
        14
    );

    let expected: &[(&str, &str)] = &[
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
    ];

    for (key, value) in expected {
        assert_eq!(
            spec.types.get(*key).map(String::as_str),
            Some(*value),
            "mismatch for api.json5 type {key}"
        );
    }
}

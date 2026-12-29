//! Validation errors returned by ParadeDB SQL and DDL builders.
//!
//! ```
//! use sea_query_paradedb::error::ValidationError;
//! use sea_query_paradedb::tokenizer::{SimpleOptions, Tokenizer};
//!
//! let tok = Tokenizer::simple(SimpleOptions::default().alias("1bad"));
//! assert!(matches!(
//!     tok.to_sql_cast(),
//!     Err(ValidationError::InvalidAlias(_))
//! ));
//! ```

use thiserror::Error;

/// Error returned when a ParadeDB tokenizer, index DDL, or query builder
/// receives invalid configuration or disallowed input.
#[derive(Debug, Clone, PartialEq, Error)]
#[non_exhaustive]
pub enum ValidationError {
    /// An unrecognized tokenizer name was supplied.
    #[error("unknown ParadeDB tokenizer: {0:?}")]
    UnknownTokenizer(String),

    /// Token filters were attached to the `literal` tokenizer, which must preserve
    /// source text verbatim. Use `literal_normalized` instead.
    #[error(
        "the `literal` tokenizer does not accept token filters; use `literal_normalized` instead"
    )]
    LiteralRejectsTokenFilters,

    /// BM25 `k1` parameter was NaN, infinite, or outside `0.0..=100.0`.
    #[error("invalid BM25 k1 value {0}: must be finite and within 0.0..=100.0")]
    InvalidK1(f64),

    /// BM25 `b` parameter was NaN, infinite, or outside `0.0..=1.0`.
    #[error("invalid BM25 b value {0}: must be finite and within 0.0..=1.0")]
    InvalidB(f64),

    /// N-gram or edge n-gram bounds were invalid (`min == 0` or `max < min`).
    #[error("invalid ngram bounds (min={min}, max={max}): require min >= 1 and max >= min")]
    InvalidNgramBounds {
        /// Minimum gram length.
        min: usize,
        /// Maximum gram length.
        max: usize,
    },

    /// `positions=true` was set on an ngram tokenizer whose min and max gram sizes differ.
    #[error("ngram positions=true requires min == max, got min={min}, max={max}")]
    InvalidNgramPositions {
        /// Minimum gram length.
        min: usize,
        /// Maximum gram length.
        max: usize,
    },

    /// `regex_pattern` tokenizer or regex query received an empty regex pattern.
    #[error("regex pattern must not be empty")]
    EmptyRegexPattern,

    /// Field alias failed the SQL identifier allowlist check.
    #[error("invalid alias {0:?}: must be 1..=63 ASCII characters matching [A-Za-z_][A-Za-z0-9_]*")]
    InvalidAlias(String),

    /// Token length filter bounds were invalid (`remove_short == 0`, `remove_long == 0`, or `remove_short > remove_long`).
    #[error(
        "invalid token length filter (remove_short={remove_short:?}, remove_long={remove_long:?})"
    )]
    InvalidTokenLength {
        /// Minimum token length to keep (tokens shorter than this are removed).
        remove_short: Option<usize>,
        /// Maximum token length to keep (tokens longer than this are removed).
        remove_long: Option<usize>,
    },

    /// A tokenizer or index option value failed validation.
    #[error("invalid value {value:?} for option `{option}`: {reason}")]
    InvalidOptionValue {
        /// Option name.
        option: &'static str,
        /// Rejected value.
        value: String,
        /// Human-readable reason.
        reason: &'static str,
    },

    /// Index DDL was built without an index name.
    #[error("ParadeDB index name must not be empty")]
    MissingIndexName,

    /// Index DDL was built without a target table.
    #[error("ParadeDB index statement requires a target table via .on(...)")]
    MissingTable,

    /// Index DDL was built with no indexed columns, fields, or vector field.
    #[error("ParadeDB index statement requires at least one key, field, or vector column")]
    EmptyIndexFields,

    /// More than one vector column was added to a single ParadeDB index.
    #[error("ParadeDB indexes support at most one vector column per index")]
    MultipleVectorFields,

    /// Vector dimensions were outside `1..=16_000`.
    #[error("invalid pdb.vector dimensions {0}: must be within 1..=16000")]
    InvalidVectorDimensions(u32),

    /// `replication` index option was neither `1` nor `2`.
    #[error("invalid replication value {0}: must be 1 or 2")]
    InvalidReplication(u8),

    /// `quantization` index option violated ParadeDB layer/bit-width constraints.
    #[error("invalid quantization configuration: {reason}")]
    InvalidQuantization {
        /// Human-readable reason.
        reason: String,
    },

    /// `training_sample_ratio` was NaN, infinite, or outside `0.0..=1.0`.
    #[error("invalid training_sample_ratio {0}: must be finite and within 0.0..=1.0")]
    InvalidTrainingSampleRatio(f64),

    /// `target_segment_count` was zero.
    #[error("invalid target_segment_count {0}: must be >= 1")]
    InvalidTargetSegmentCount(u32),

    /// `target_leaf_size` was zero.
    #[error("invalid target_leaf_size {0}: must be >= 1")]
    InvalidTargetLeafSize(u32),

    /// `ALTER INDEX` was built with no `SET` or `RESET` options.
    #[error("ALTER INDEX statement requires at least one SET or RESET option")]
    EmptyAlterOptions,

    /// A composite field had no columns.
    #[error("composite ParadeDB field requires at least one column")]
    EmptyCompositeColumns,

    /// A JSON sub-path had an empty path or empty segment.
    #[error("JSON sub-path must contain at least one non-empty key")]
    EmptyJsonPath,

    /// A concurrent DDL operation was attempted inside an active transaction.
    #[error(
        "CONCURRENTLY cannot run inside a transaction; set MigrationTrait::use_transaction() to Some(false)"
    )]
    ConcurrentInTransaction,

    /// Partial-index `WHERE` SQL could not be rendered.
    #[error("failed to render partial-index WHERE predicate: {0}")]
    InvalidWhereClause(String),

    /// An indexed SQL expression could not be rendered.
    #[error("failed to render indexed SQL expression: {0}")]
    InvalidExpression(String),

    /// PostgreSQL rejected more than 32 index columns and no composite wrapper was used.
    #[error(
        "ParadeDB index has {0} columns; PostgreSQL allows 32. Wrap extra fields in ParadeDbField::composite"
    )]
    TooManyIndexColumns(usize),

    /// A vector index used a scalar `partition_by` without opting into the required GUC.
    #[error(
        "vector indexes partition by the vector field unless partition_by is '' or the vector column; other partition_by values require .allow_scalar_partition() and SET paradedb.vector_allow_scalar_partition = on"
    )]
    VectorScalarPartitionRequiresGuc,

    /// `mutable_segment_rows` was zero.
    #[error("invalid mutable_segment_rows {0}: must be >= 1")]
    InvalidMutableSegmentRows(u64),

    /// Installed `pg_search` is older than the supported floor.
    #[error("pg_search {found} is below the supported floor {floor}")]
    UnsupportedPgSearchVersion {
        /// Version reported by `pg_extension.extversion` or `pdb.version_info()`.
        found: String,
        /// Minimum supported version.
        floor: &'static str,
    },

    /// A `pdb.parse` or `pdb.parse_with_field` query exceeded the configured length cap.
    #[error("parse query length {len} exceeds maximum allowed length {max}")]
    ParseQueryTooLong {
        /// Length in Unicode scalar values (characters).
        len: usize,
        /// Maximum allowed length.
        max: usize,
    },

    /// `ParseOptions.max_length` was zero or greater than [`crate::search::MAX_PARSE_QUERY_LEN`].
    #[error("invalid parse max_length {0}: must be within 1..=512")]
    InvalidParseMaxLength(usize),

    /// A `pdb.parse` or `pdb.parse_with_field` query was empty or whitespace-only.
    #[error("parse query must not be empty")]
    EmptyParseQuery,

    /// Fuzzy edit distance was outside ParadeDB's supported range `0..=2`.
    #[error("invalid fuzzy edit distance {0}: must be within 0..=2")]
    InvalidFuzzyDistance(u8),

    /// `::pdb.boost(factor)` received a non-finite factor or a value outside `-2048..=2048`.
    #[error("invalid boost factor {0}: must be finite and within -2048..=2048")]
    InvalidBoostFactor(f32),

    /// A regex query pattern exceeded [`crate::search::MAX_REGEX_PATTERN_LEN`].
    #[error("regex pattern length {len} exceeds maximum allowed length {max}")]
    RegexPatternTooLong {
        /// Length in Unicode scalar values (characters).
        len: usize,
        /// Maximum allowed length.
        max: usize,
    },

    /// `max_expansion` / `max_expansions` was zero.
    #[error("invalid {option} {value}: must be >= 1")]
    InvalidMaxExpansion {
        /// Option name (`max_expansion` or `max_expansions`).
        option: &'static str,
        /// Rejected value.
        value: u32,
    },

    /// A bound PostgreSQL range was inverted, empty, or used an unsupported value.
    #[error("invalid PostgreSQL range: {0}")]
    InvalidRange(String),

    /// A lexical query string was empty or whitespace-only.
    #[error("lexical query value must not be empty")]
    EmptyQueryValue,

    /// A token array for a match or phrase builder was empty.
    #[error("{0} requires at least one token")]
    EmptyTokenArray(&'static str),

    /// `::pdb.const(score)` received a non-finite or negative score.
    #[error("invalid const score {0}: must be finite and >= 0.0")]
    InvalidConstScore(f32),

    /// `pdb.prox_array` received no clauses.
    #[error("pdb.prox_array requires at least one proximity clause")]
    EmptyProximityArray,

    /// `pdb.regex_phrase` received no regex patterns.
    #[error("pdb.regex_phrase requires at least one regex pattern")]
    EmptyRegexPhrase,

    /// `pdb.phrase_prefix` received no terms.
    #[error("pdb.phrase_prefix requires at least one term")]
    EmptyPhrasePrefix,

    /// `pdb.more_like_this` `fields` included a JSON field path, which ParadeDB rejects.
    #[error(
        "pdb.more_like_this does not support JSON field {0:?} in fields; pass a top-level indexed column or alias name"
    )]
    InvalidMoreLikeThisJsonField(String),

    /// A `pdb.more_like_this` option failed validation.
    #[error("invalid pdb.more_like_this option `{option}`: {reason}")]
    InvalidMoreLikeThisOption {
        /// Option name.
        option: &'static str,
        /// Human-readable reason.
        reason: &'static str,
    },

    /// `pdb.more_like_this` document must be a JSON object.
    #[error("pdb.more_like_this document must be a JSON object")]
    InvalidMoreLikeThisDocument,

    /// `fields` was passed to the document form of `pdb.more_like_this`.
    #[error(
        "pdb.more_like_this(document) does not accept fields; put the field names in the JSON document keys"
    )]
    MoreLikeThisDocumentRejectsFields,

    /// A highlighting option on `pdb.snippet`, `pdb.snippets`, or `pdb.snippet_positions` was invalid.
    #[error("invalid snippet option `{option}`: {reason}")]
    InvalidSnippetOption {
        /// Option name.
        option: &'static str,
        /// Human-readable reason.
        reason: &'static str,
    },

    /// Highlighting was combined with a fuzzy search query, which ParadeDB does not support.
    #[error(
        "ParadeDB highlighting (pdb.snippet / pdb.snippets / pdb.snippet_positions) is not supported for fuzzy search queries"
    )]
    FuzzyHighlightingUnsupported,

    /// A query using snippets or Top-K scoring did not specify a top-level `LIMIT`.
    #[error("query using {context} requires a top-level LIMIT clause")]
    MissingLimit {
        /// Feature requiring a LIMIT (e.g. "snippets", "score Top-K").
        context: &'static str,
    },

    /// A query using `pdb.score`, `pdb.explain_score`, or snippets has no ParadeDB predicate.
    #[error(
        "query using {context} requires a ParadeDB search operator on the same table (or .pdb_all(key))"
    )]
    MissingParadeDbPredicate {
        /// Feature requiring a ParadeDB operator.
        context: &'static str,
    },

    /// A diagnostic function received an empty required identifier or target argument.
    #[error("diagnostic argument `{0}` must not be empty")]
    EmptyDiagnosticTarget(&'static str),

    /// `sample_rate` on `pdb.verify_index` / `pdb.verify_all_indexes` was NaN, infinite, or outside `0.0..=1.0`.
    #[error("invalid sample_rate {0}: must be finite and within 0.0..=1.0")]
    InvalidSampleRate(f64),

    /// `blockno` on `pdb.page_info` was negative.
    #[error("invalid metadata block number {0}: must be >= 0")]
    InvalidBlockNumber(i64),

    /// `ctid` on `pdb.find_ctid` was not a valid PostgreSQL `(block,offset)` tuple identifier.
    #[error("invalid PostgreSQL ctid {0:?}: expected '(block,offset)' with non-negative integers")]
    InvalidCtid(String),

    /// `EXPLAIN (BUFFERS)` was requested without `ANALYZE`.
    #[error("EXPLAIN BUFFERS requires ANALYZE on PostgreSQL 15-17; enable analyze(true)")]
    ExplainBuffersRequireAnalyze,

    /// The statement passed to `EXPLAIN` already starts with `EXPLAIN`.
    #[error("EXPLAIN helper received a statement that already starts with EXPLAIN")]
    ExplainStatementAlreadyExplained,

    /// The statement passed to `EXPLAIN` contained more than one SQL statement.
    #[error("EXPLAIN helper requires a single SQL statement")]
    ExplainMultipleStatements,

    /// `pdb.snippet_positions` JSON could not be decoded into `[start, end)` pairs.
    #[error("invalid pdb.snippet_positions payload: {0}")]
    InvalidSnippetPositions(String),

    /// A search-result projection requested a column (such as `distance`) whose expression
    /// was not supplied on `ParadeDbProjection`.
    #[error("search result projection `{0}` requires a matching expression on ParadeDbProjection")]
    UnsupportedSearchProjection(&'static str),

    /// A `pdb.agg` specification was malformed (empty field, invalid bounds, or non-object JSON).
    #[error("invalid ParadeDB aggregation specification: {0}")]
    InvalidAggSpec(String),

    /// `pdb.combine_agg` does not support `filter` JSON aggregates.
    #[error(
        "pdb.combine_agg does not support filter JSON aggregates; use Agg::value_count on a non-null scalar field instead"
    )]
    CombineAggRejectsFilter,

    /// Multiple `pdb.agg` calls in the same query specified different visibility modes.
    #[error(
        "all pdb.agg calls in a single query must use the same visibility mode; found: {}",
        found.join(", ")
    )]
    MixedAggregateVisibility {
        /// Distinct visibility modes detected in the query.
        found: Vec<String>,
    },

    /// A vector value was empty, exceeded 16,000 dimensions, or contained NaN / infinity.
    #[error("invalid ParadeDB vector: {0}")]
    InvalidVector(String),

    /// Mixing `pdb.score()` / `pdb.explain_score()` with a vector distance `ORDER BY` is unsupported.
    #[error(
        "combining pdb.score() with a vector distance ORDER BY is unsupported in ParadeDB 0.28.4+ and falls back to a Postgres sort; use hybrid::rrf() instead"
    )]
    ScoreAndVectorOrderUnsupported,

    /// Vector distance `ORDER BY` violated ParadeDB pushdown rules (must be `ASC NULLS LAST`).
    #[error("invalid vector ORDER BY: {0}")]
    InvalidVectorOrder(String),

    /// Vector search `ORDER BY` exceeded the maximum of 4 tiebreaker columns (5 sort keys total).
    #[error("vector ORDER BY has {count} tiebreakers, exceeding ParadeDB's maximum of {max}")]
    TooManyVectorTiebreakers {
        /// Number of tiebreakers supplied.
        count: usize,
        /// Maximum supported tiebreakers (4).
        max: usize,
    },

    /// Field Top-K `ORDER BY` exceeded the maximum of 3 columns.
    #[error("field Top-K ORDER BY has {count} columns, exceeding ParadeDB's maximum of {max}")]
    TooManyTopKOrderKeys {
        /// Number of ORDER BY columns supplied.
        count: usize,
        /// Maximum supported field Top-K ORDER BY columns (3).
        max: usize,
    },

    /// Outer-query vector distance threshold was NaN or infinite.
    #[error("invalid vector distance threshold {0}: must be finite")]
    InvalidDistanceThreshold(f64),

    /// A vector distance operator (`<->`, `<=>`, `<#>`) was placed inside `WHERE`.
    #[error(
        "ParadeDB does not push vector distance predicates in WHERE; order by distance ASC NULLS LAST with LIMIT and wrap with vector::filter_distance_threshold() for an outer threshold"
    )]
    WhereVectorDistanceUnsupported,

    /// A vector distance `ORDER BY` query is missing a `LIMIT`.
    #[error("vector distance ORDER BY requires a LIMIT for ParadeDB ANN pushdown")]
    MissingVectorLimit,

    /// A hybrid Reciprocal Rank Fusion (`hybrid::rrf`) builder configuration was invalid.
    #[error("invalid hybrid RRF configuration: {0}")]
    InvalidRrfConfig(String),

    /// A row-returning ParadeDB join query is missing a `LIMIT`.
    #[error("row-returning ParadeDB join queries require a LIMIT for join pushdown")]
    MissingJoinLimit,

    /// A `JoinPushdown` configuration or join score weight was invalid.
    #[error("invalid ParadeDB join pushdown configuration: {0}")]
    InvalidJoinConfig(String),

    /// Vector `ORDER BY` on a join used a tiebreaker from a different table than the vector column.
    #[error(
        "vector ORDER BY on a join must use tiebreakers from the vector table {vector_table:?}, got {tiebreak_table:?}"
    )]
    JoinVectorTiebreakTableMismatch {
        /// Table owning the vector column.
        vector_table: String,
        /// Table owning the mismatched tiebreaker column.
        tiebreak_table: String,
    },

    /// A `pdb.json_dynamic` rule or rule ordering was invalid.
    #[error("invalid pdb.json_dynamic rule: {0}")]
    InvalidJsonDynamicRule(String),

    /// `ScoreVisibility::Omit` was requested, so `pdb.score()` was intentionally omitted.
    #[error("pdb.score() was omitted because ScoreVisibility::Omit was selected")]
    ScoreOmittedByVisibility,

    /// An `OFFSET` exceeded the configured Top-K offset cap (default 1,000); use keyset `SearchAfter` instead.
    #[error(
        "OFFSET {offset} exceeds Top-K cap {max}; use keyset pagination (SearchAfter) for deep paging"
    )]
    OffsetExceedsCap {
        /// Requested offset.
        offset: u64,
        /// Maximum permitted offset.
        max: u64,
    },

    /// `multi_match` was called with an empty field list.
    #[error("multi_match requires at least one field")]
    EmptyMultiMatchFields,

    /// `boolean` query had no `must`, `should`, `must_not`, or `filter` clauses.
    #[error("boolean query requires at least one clause")]
    EmptyBooleanQuery,

    /// `UNION ALL` was attempted for multi-field search where a single `OR` is required.
    #[error("UNION ALL is not allowed for multi-field search; use OR / multi_match instead")]
    UnionAllMultiFieldNotAllowed,

    /// `FiltersAgg` was built with no named filter buckets.
    #[error("filters aggregation requires at least one named filter bucket")]
    EmptyFiltersAgg,

    /// An optional vector type (`halfvec`, `sparsevec`, `bit`) is not supported by the connected server.
    #[error("vector type {vector_type} is not supported on pg_search {server_version}")]
    UnsupportedVectorType {
        /// Vector type name.
        vector_type: String,
        /// Connected pg_search version.
        server_version: String,
    },

    /// Vector dimensions did not match the expected column dimension.
    #[error("vector dimension mismatch: expected {expected}, got {actual}")]
    DimensionMismatch {
        /// Expected vector dimension.
        expected: usize,
        /// Actual vector dimension.
        actual: usize,
    },

    /// Keyset `SearchAfter` configuration was empty or invalid.
    #[error("invalid SearchAfter keyset configuration: {0}")]
    InvalidSearchAfter(String),

    /// `case_order_union_all` received an empty list of ordered key values.
    #[error("case_order_union_all requires at least one key value")]
    EmptyCaseOrderValues,

    /// A ParadeDB GUC value failed validation.
    #[error("invalid value {value:?} for GUC {guc}")]
    InvalidGucValue {
        /// GUC name.
        guc: String,
        /// Invalid value.
        value: String,
    },

    /// A SQL identifier was empty or contained invalid characters.
    #[error("invalid SQL identifier: {0}")]
    InvalidIdentifier(String),

    /// A chunked search (`ChunkSearchBuilder`) configuration was invalid.
    #[error("invalid chunk search configuration: {0}")]
    InvalidChunkSearchConfig(String),
}

//! Typed PostgreSQL GUC helpers for every ParadeDB (`pg_search`) runtime setting.
//!
//! Covers all settings on the ParadeDB Configuration Reference: planner, Top-K,
//! aggregates, synonyms, vector search, parallel / MPP execution, columnar
//! execution, term-set pushdown, index maintenance, and PostgreSQL 17+ connect banner.
//!
//! ```
//! use sea_query_paradedb::guc::{GucValue, ParadeDbGuc, PlannerWarningsLevel};
//!
//! assert_eq!(
//!     ParadeDbGuc::PlannerWarnings
//!         .set_local_sql(&GucValue::PlannerWarnings(PlannerWarningsLevel::Error))
//!         .unwrap(),
//!     "SET LOCAL paradedb.planner_warnings = 'error'"
//! );
//! assert_eq!(ParadeDbGuc::EnableCustomScan.reset_sql(), "RESET paradedb.enable_custom_scan");
//! assert_eq!(ParadeDbGuc::VectorClusterMaxProbe.show_sql(), "SHOW paradedb.vector_cluster_max_probe");
//! ```

use crate::error::ValidationError;
use crate::tokenizer::quote_sql_string;

/// Valid values for `paradedb.planner_warnings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlannerWarningsLevel {
    /// Suppress planner warnings.
    Off,
    /// Emit planner warnings as PostgreSQL `WARNING`s (default).
    Warn,
    /// Escalate planner warnings (including deprecated V1 SQL) to `ERROR`.
    Error,
}

impl PlannerWarningsLevel {
    /// Returns the PostgreSQL GUC string value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// Typed value passed to `SET` / `SET LOCAL` for a [`ParadeDbGuc`].
#[derive(Debug, Clone, PartialEq)]
pub enum GucValue {
    /// Boolean (`on` / `off`).
    Bool(bool),
    /// Signed 64-bit integer.
    Int(i64),
    /// Floating-point number.
    Float(f64),
    /// Quoted text value.
    Text(String),
    /// `paradedb.planner_warnings` level.
    PlannerWarnings(PlannerWarningsLevel),
}

impl GucValue {
    /// Renders the SQL right-hand side of `SET <guc> = <value>`.
    pub fn to_sql_literal(&self, guc_name: &str) -> Result<String, ValidationError> {
        match self {
            Self::Bool(b) => Ok(if *b { "on" } else { "off" }.to_string()),
            Self::Int(v) => Ok(v.to_string()),
            Self::Float(v) => {
                if !v.is_finite() {
                    return Err(ValidationError::InvalidGucValue {
                        guc: guc_name.to_string(),
                        value: v.to_string(),
                    });
                }
                Ok(v.to_string())
            }
            Self::Text(s) => {
                if s.contains('\0') {
                    return Err(ValidationError::InvalidGucValue {
                        guc: guc_name.to_string(),
                        value: s.clone(),
                    });
                }
                Ok(quote_sql_string(s))
            }
            Self::PlannerWarnings(level) => Ok(quote_sql_string(level.as_str())),
        }
    }
}

/// Every runtime GUC documented on the ParadeDB Configuration Reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParadeDbGuc {
    /// `paradedb.enable_custom_scan`
    EnableCustomScan,
    /// `paradedb.enable_custom_scan_without_operator`
    EnableCustomScanWithoutOperator,
    /// `paradedb.enable_aggregate_custom_scan`
    EnableAggregateCustomScan,
    /// `paradedb.enable_join_custom_scan`
    EnableJoinCustomScan,
    /// `paradedb.enable_range_partitioned_join`
    EnableRangePartitionedJoin,
    /// `paradedb.enable_rank_join`
    EnableRankJoin,
    /// `paradedb.planner_warnings`
    PlannerWarnings,
    /// `paradedb.enable_filter_pushdown`
    EnableFilterPushdown,
    /// `paradedb.enable_segment_pruning`
    EnableSegmentPruning,
    /// `paradedb.enable_heuristic_selectivity`
    EnableHeuristicSelectivity,
    /// `paradedb.expensive_query_cost_factor`
    ExpensiveQueryCostFactor,
    /// `paradedb.explain_recursive_estimates`
    ExplainRecursiveEstimates,
    /// `paradedb.per_tuple_cost`
    PerTupleCost,
    /// `paradedb.visibility_threshold`
    VisibilityThreshold,
    /// `paradedb.disjunction_pruning`
    DisjunctionPruning,
    /// `paradedb.hash_join_filter_pushdown`
    HashJoinFilterPushdown,
    /// `paradedb.hash_join_inlist_max_distinct_values`
    HashJoinInlistMaxDistinctValues,
    /// `paradedb.hash_join_inlist_max_size`
    HashJoinInlistMaxSize,
    /// `paradedb.rank_join_min_rows`
    RankJoinMinRows,
    /// `paradedb.rank_join_unscored_selectivity_threshold`
    RankJoinUnscoredSelectivityThreshold,
    /// `paradedb.dynamic_filter_batch_size`
    DynamicFilterBatchSize,
    /// `paradedb.enable_segmented_topk`
    EnableSegmentedTopk,
    /// `paradedb.limit_fetch_multiplier`
    LimitFetchMultiplier,
    /// `paradedb.max_topk_chunk_size`
    MaxTopkChunkSize,
    /// `paradedb.topk_retry_scale_factor`
    TopkRetryScaleFactor,
    /// `paradedb.max_term_agg_buckets`
    MaxTermAggBuckets,
    /// `paradedb.max_window_aggregate_response_bytes`
    MaxWindowAggregateResponseBytes,
    /// `paradedb.synonyms_max_alternatives`
    SynonymsMaxAlternatives,
    /// `paradedb.synonyms_max_rules_per_key`
    SynonymsMaxRulesPerKey,
    /// `paradedb.vector_adaptive_probing`
    VectorAdaptiveProbing,
    /// `paradedb.vector_allow_scalar_partition`
    VectorAllowScalarPartition,
    /// `paradedb.vector_cluster_max_probe`
    VectorClusterMaxProbe,
    /// `paradedb.vector_clustering_threshold`
    VectorClusteringThreshold,
    /// `paradedb.vector_fixed_probe_cost_rows`
    VectorFixedProbeCostRows,
    /// `paradedb.vector_rank_join_unscored_selectivity_threshold`
    VectorRankJoinUnscoredSelectivityThreshold,
    /// `paradedb.vector_stats`
    VectorStats,
    /// `paradedb.min_rows_per_worker`
    MinRowsPerWorker,
    /// `paradedb.mpp_debug`
    MppDebug,
    /// `paradedb.mpp_min_rows`
    MppMinRows,
    /// `paradedb.mpp_queue_size`
    MppQueueSize,
    /// `paradedb.mpp_test_panic_in_worker`
    MppTestPanicInWorker,
    /// `paradedb.mpp_trace`
    MppTrace,
    /// `paradedb.spill_to_disk`
    SpillToDisk,
    /// `paradedb.enable_columnar_exec`
    EnableColumnarExec,
    /// `paradedb.columnar_exec_column_threshold`
    ColumnarExecColumnThreshold,
    /// `paradedb.max_term_set_size`
    MaxTermSetSize,
    /// `paradedb.term_set_bitset_max_density_multi`
    TermSetBitsetMaxDensityMulti,
    /// `paradedb.term_set_bitset_max_density_unique`
    TermSetBitsetMaxDensityUnique,
    /// `paradedb.term_set_gallop_enabled`
    TermSetGallopEnabled,
    /// `paradedb.auto_set_vacuum_index_cleanup`
    AutoSetVacuumIndexCleanup,
    /// `paradedb.enable_bitmap_postings`
    EnableBitmapPostings,
    /// `paradedb.enable_mutable_segment_cache`
    EnableMutableSegmentCache,
    /// `paradedb.global_enable_background_merging`
    GlobalEnableBackgroundMerging,
    /// `paradedb.global_mutable_segment_rows`
    GlobalMutableSegmentRows,
    /// `paradedb.global_target_segment_count`
    GlobalTargetSegmentCount,
    /// `paradedb.index_build_summary_min_duration`
    IndexBuildSummaryMinDuration,
    /// `paradedb.mutable_segment_cache_size`
    MutableSegmentCacheSize,
    /// `paradedb.mutable_sweep_interval`
    MutableSweepInterval,
    /// `pdb.enable_connect_banner`
    EnableConnectBanner,
}

impl ParadeDbGuc {
    /// All documented ParadeDB GUCs, used for parity checks.
    pub const ALL: &'static [Self] = &[
        Self::EnableCustomScan,
        Self::EnableCustomScanWithoutOperator,
        Self::EnableAggregateCustomScan,
        Self::EnableJoinCustomScan,
        Self::EnableRangePartitionedJoin,
        Self::EnableRankJoin,
        Self::PlannerWarnings,
        Self::EnableFilterPushdown,
        Self::EnableSegmentPruning,
        Self::EnableHeuristicSelectivity,
        Self::ExpensiveQueryCostFactor,
        Self::ExplainRecursiveEstimates,
        Self::PerTupleCost,
        Self::VisibilityThreshold,
        Self::DisjunctionPruning,
        Self::HashJoinFilterPushdown,
        Self::HashJoinInlistMaxDistinctValues,
        Self::HashJoinInlistMaxSize,
        Self::RankJoinMinRows,
        Self::RankJoinUnscoredSelectivityThreshold,
        Self::DynamicFilterBatchSize,
        Self::EnableSegmentedTopk,
        Self::LimitFetchMultiplier,
        Self::MaxTopkChunkSize,
        Self::TopkRetryScaleFactor,
        Self::MaxTermAggBuckets,
        Self::MaxWindowAggregateResponseBytes,
        Self::SynonymsMaxAlternatives,
        Self::SynonymsMaxRulesPerKey,
        Self::VectorAdaptiveProbing,
        Self::VectorAllowScalarPartition,
        Self::VectorClusterMaxProbe,
        Self::VectorClusteringThreshold,
        Self::VectorFixedProbeCostRows,
        Self::VectorRankJoinUnscoredSelectivityThreshold,
        Self::VectorStats,
        Self::MinRowsPerWorker,
        Self::MppDebug,
        Self::MppMinRows,
        Self::MppQueueSize,
        Self::MppTestPanicInWorker,
        Self::MppTrace,
        Self::SpillToDisk,
        Self::EnableColumnarExec,
        Self::ColumnarExecColumnThreshold,
        Self::MaxTermSetSize,
        Self::TermSetBitsetMaxDensityMulti,
        Self::TermSetBitsetMaxDensityUnique,
        Self::TermSetGallopEnabled,
        Self::AutoSetVacuumIndexCleanup,
        Self::EnableBitmapPostings,
        Self::EnableMutableSegmentCache,
        Self::GlobalEnableBackgroundMerging,
        Self::GlobalMutableSegmentRows,
        Self::GlobalTargetSegmentCount,
        Self::IndexBuildSummaryMinDuration,
        Self::MutableSegmentCacheSize,
        Self::MutableSweepInterval,
        Self::EnableConnectBanner,
    ];

    /// Returns the exact PostgreSQL GUC parameter name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::EnableCustomScan => "paradedb.enable_custom_scan",
            Self::EnableCustomScanWithoutOperator => "paradedb.enable_custom_scan_without_operator",
            Self::EnableAggregateCustomScan => "paradedb.enable_aggregate_custom_scan",
            Self::EnableJoinCustomScan => "paradedb.enable_join_custom_scan",
            Self::EnableRangePartitionedJoin => "paradedb.enable_range_partitioned_join",
            Self::EnableRankJoin => "paradedb.enable_rank_join",
            Self::PlannerWarnings => "paradedb.planner_warnings",
            Self::EnableFilterPushdown => "paradedb.enable_filter_pushdown",
            Self::EnableSegmentPruning => "paradedb.enable_segment_pruning",
            Self::EnableHeuristicSelectivity => "paradedb.enable_heuristic_selectivity",
            Self::ExpensiveQueryCostFactor => "paradedb.expensive_query_cost_factor",
            Self::ExplainRecursiveEstimates => "paradedb.explain_recursive_estimates",
            Self::PerTupleCost => "paradedb.per_tuple_cost",
            Self::VisibilityThreshold => "paradedb.visibility_threshold",
            Self::DisjunctionPruning => "paradedb.disjunction_pruning",
            Self::HashJoinFilterPushdown => "paradedb.hash_join_filter_pushdown",
            Self::HashJoinInlistMaxDistinctValues => {
                "paradedb.hash_join_inlist_max_distinct_values"
            }
            Self::HashJoinInlistMaxSize => "paradedb.hash_join_inlist_max_size",
            Self::RankJoinMinRows => "paradedb.rank_join_min_rows",
            Self::RankJoinUnscoredSelectivityThreshold => {
                "paradedb.rank_join_unscored_selectivity_threshold"
            }
            Self::DynamicFilterBatchSize => "paradedb.dynamic_filter_batch_size",
            Self::EnableSegmentedTopk => "paradedb.enable_segmented_topk",
            Self::LimitFetchMultiplier => "paradedb.limit_fetch_multiplier",
            Self::MaxTopkChunkSize => "paradedb.max_topk_chunk_size",
            Self::TopkRetryScaleFactor => "paradedb.topk_retry_scale_factor",
            Self::MaxTermAggBuckets => "paradedb.max_term_agg_buckets",
            Self::MaxWindowAggregateResponseBytes => "paradedb.max_window_aggregate_response_bytes",
            Self::SynonymsMaxAlternatives => "paradedb.synonyms_max_alternatives",
            Self::SynonymsMaxRulesPerKey => "paradedb.synonyms_max_rules_per_key",
            Self::VectorAdaptiveProbing => "paradedb.vector_adaptive_probing",
            Self::VectorAllowScalarPartition => "paradedb.vector_allow_scalar_partition",
            Self::VectorClusterMaxProbe => "paradedb.vector_cluster_max_probe",
            Self::VectorClusteringThreshold => "paradedb.vector_clustering_threshold",
            Self::VectorFixedProbeCostRows => "paradedb.vector_fixed_probe_cost_rows",
            Self::VectorRankJoinUnscoredSelectivityThreshold => {
                "paradedb.vector_rank_join_unscored_selectivity_threshold"
            }
            Self::VectorStats => "paradedb.vector_stats",
            Self::MinRowsPerWorker => "paradedb.min_rows_per_worker",
            Self::MppDebug => "paradedb.mpp_debug",
            Self::MppMinRows => "paradedb.mpp_min_rows",
            Self::MppQueueSize => "paradedb.mpp_queue_size",
            Self::MppTestPanicInWorker => "paradedb.mpp_test_panic_in_worker",
            Self::MppTrace => "paradedb.mpp_trace",
            Self::SpillToDisk => "paradedb.spill_to_disk",
            Self::EnableColumnarExec => "paradedb.enable_columnar_exec",
            Self::ColumnarExecColumnThreshold => "paradedb.columnar_exec_column_threshold",
            Self::MaxTermSetSize => "paradedb.max_term_set_size",
            Self::TermSetBitsetMaxDensityMulti => "paradedb.term_set_bitset_max_density_multi",
            Self::TermSetBitsetMaxDensityUnique => "paradedb.term_set_bitset_max_density_unique",
            Self::TermSetGallopEnabled => "paradedb.term_set_gallop_enabled",
            Self::AutoSetVacuumIndexCleanup => "paradedb.auto_set_vacuum_index_cleanup",
            Self::EnableBitmapPostings => "paradedb.enable_bitmap_postings",
            Self::EnableMutableSegmentCache => "paradedb.enable_mutable_segment_cache",
            Self::GlobalEnableBackgroundMerging => "paradedb.global_enable_background_merging",
            Self::GlobalMutableSegmentRows => "paradedb.global_mutable_segment_rows",
            Self::GlobalTargetSegmentCount => "paradedb.global_target_segment_count",
            Self::IndexBuildSummaryMinDuration => "paradedb.index_build_summary_min_duration",
            Self::MutableSegmentCacheSize => "paradedb.mutable_segment_cache_size",
            Self::MutableSweepInterval => "paradedb.mutable_sweep_interval",
            Self::EnableConnectBanner => "pdb.enable_connect_banner",
        }
    }

    /// Renders `SET LOCAL <guc> = <value>`.
    pub fn set_local_sql(self, value: &GucValue) -> Result<String, ValidationError> {
        let name = self.name();
        let lit = value.to_sql_literal(name)?;
        Ok(format!("SET LOCAL {name} = {lit}"))
    }

    /// Renders `SET <guc> = <value>`.
    pub fn set_sql(self, value: &GucValue) -> Result<String, ValidationError> {
        let name = self.name();
        let lit = value.to_sql_literal(name)?;
        Ok(format!("SET {name} = {lit}"))
    }

    /// Renders `RESET <guc>`.
    #[must_use]
    pub fn reset_sql(self) -> String {
        format!("RESET {}", self.name())
    }

    /// Renders `SHOW <guc>`.
    #[must_use]
    pub fn show_sql(self) -> String {
        format!("SHOW {}", self.name())
    }
}

/// Renders `SET LOCAL <guc> = <value>`.
pub fn set_local_sql(guc: ParadeDbGuc, value: GucValue) -> Result<String, ValidationError> {
    guc.set_local_sql(&value)
}

/// Renders `SET <guc> = <value>`.
pub fn set_sql(guc: ParadeDbGuc, value: GucValue) -> Result<String, ValidationError> {
    guc.set_sql(&value)
}

/// Renders `RESET <guc>`.
#[must_use]
pub fn reset_sql(guc: ParadeDbGuc) -> String {
    guc.reset_sql()
}

/// Renders `SHOW <guc>`.
#[must_use]
pub fn show_sql(guc: ParadeDbGuc) -> String {
    guc.show_sql()
}

//! SeaORM `Select<E>` extension trait for ParadeDB scoring, snippets, and `LIMIT` enforcement.
//!
//! ```
//! use sea_orm::{DbBackend, EntityTrait, QueryFilter, QueryTrait};
//! use sea_orm_paradedb::prelude::*;
//!
//! mod mock_items {
//!     use sea_orm::entity::prelude::*;
//!     #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
//!     #[sea_orm(table_name = "mock_items")]
//!     pub struct Model {
//!         #[sea_orm(primary_key)]
//!         pub id: i32,
//!         pub description: String,
//!     }
//!     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
//!     pub enum Relation {}
//!     impl ActiveModelBehavior for ActiveModel {}
//! }
//!
//! let select = mock_items::Entity::find()
//!     .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
//!     .pdb_select_score(mock_items::Column::Id, "score", sea_orm_paradedb::search::ScoreVisibility::PrivateIndex)
//!     .unwrap()
//!     .pdb_snippet_as(
//!         mock_items::Column::Description,
//!         "snippet",
//!         SnippetOptions::default().max_num_chars(120),
//!     )
//!     .unwrap()
//!     .pdb_order_by_score_desc(mock_items::Column::Id)
//!     .unwrap()
//!     .pdb_limit(10)
//!     .unwrap();
//!
//! let sql = select.pdb_checked().unwrap().into_select().build(DbBackend::Postgres).sql;
//! assert!(sql.contains("pdb.score"));
//! assert!(sql.contains("pdb.snippet"));
//! assert!(sql.contains("LIMIT"));
//! ```

use sea_orm::{
    ColumnTrait, ConnectionTrait, EntityTrait, FromQueryResult, QueryFilter, QueryOrder,
    QuerySelect, QueryTrait, Select,
};
use sea_query::{Expr, IntoTableRef, JoinType as SqJoinType, NullOrdering, Order, SelectStatement};

use crate::agg::{Agg, AggregateVisibility, FiltersAgg, validate_select_for_agg};
use crate::column_ext::ParadeDbColumnExt;
use crate::error::{ParadeDbError, ValidationError};
use crate::facet::decode_facet;
use crate::indexing::PartialIndexPredicate;
use crate::indexing::VectorMetric;
use crate::join::JoinType;
use crate::join::{self, JoinPushdown};
use crate::page::{DEFAULT_MAX_TOP_K_OFFSET, SearchAfter, validate_offset};
use crate::search::{
    self, AutocompleteOptions, BooleanQuery, MultiMatchOptions, ScoreVisibility, SnippetOptions,
    SnippetPositionsOptions, SnippetsOptions, validate_result_alias, validate_select_for_score,
    validate_select_for_snippet, validate_select_limit,
};
use crate::search_result::{ParadeDbProjection, ParadeDbSearchResult};
use crate::vector::{
    self, IntoPdbVector, MAX_VECTOR_TIEBREAKERS, UnfilteredAnnShape, validate_field_top_k_keys,
    validate_no_score_and_vector, validate_no_where_vector_distance,
};
use serde::de::DeserializeOwned;

/// A SeaORM [`Select`] whose ParadeDB scoring, snippet, and `LIMIT` rules have already
/// been validated.
///
/// Fetch methods on this type always re-check those rules before talking to the database.
/// Prefer this wrapper, or the `pdb_*_checked` helpers, over calling [`Select::all`] on a
/// scored or highlighted query.
#[derive(Debug, Clone)]
pub struct ParadeDbCheckedSelect<E: EntityTrait> {
    select: Select<E>,
}

impl<E: EntityTrait> ParadeDbCheckedSelect<E> {
    /// Wraps a SeaORM [`Select`] so fetch methods enforce ParadeDB validation.
    #[must_use]
    pub fn new(select: Select<E>) -> Self {
        Self { select }
    }

    /// Transforms the inner [`Select`] with an infallible closure.
    #[must_use]
    pub fn map(self, f: impl FnOnce(Select<E>) -> Select<E>) -> Self {
        Self {
            select: f(self.select),
        }
    }

    /// Transforms the inner [`Select`] with a fallible ParadeDB builder closure.
    pub fn try_map(
        self,
        f: impl FnOnce(Select<E>) -> Result<Select<E>, ValidationError>,
    ) -> Result<Self, ValidationError> {
        Ok(Self {
            select: f(self.select)?,
        })
    }

    /// Returns the validated inner [`Select`].
    #[must_use]
    pub fn into_select(self) -> Select<E> {
        self.select
    }

    /// Loads every matching model after re-validating ParadeDB query rules.
    pub async fn all<C: ConnectionTrait>(self, db: &C) -> Result<Vec<E::Model>, ParadeDbError>
    where
        E::Model: Send,
    {
        let select = self.select.pdb_require_limit()?;
        select.all(db).await.map_err(ParadeDbError::from)
    }

    /// Loads every matching custom result after re-validating ParadeDB query rules.
    pub async fn into_model<C, M>(self, db: &C) -> Result<Vec<M>, ParadeDbError>
    where
        C: ConnectionTrait,
        M: FromQueryResult + Send,
    {
        let select = self.select.pdb_require_limit()?;
        select
            .into_model::<M>()
            .all(db)
            .await
            .map_err(ParadeDbError::from)
    }

    /// Loads at most one matching model after re-validating ParadeDB query rules.
    pub async fn one<C: ConnectionTrait>(self, db: &C) -> Result<Option<E::Model>, ParadeDbError>
    where
        E::Model: Send,
    {
        let select = self.select.pdb_require_limit()?;
        select.one(db).await.map_err(ParadeDbError::from)
    }

    /// Loads at most one matching custom result after re-validating ParadeDB query rules.
    pub async fn into_model_one<C, M>(self, db: &C) -> Result<Option<M>, ParadeDbError>
    where
        C: ConnectionTrait,
        M: FromQueryResult + Send,
    {
        let select = self.select.pdb_require_limit()?;
        select
            .into_model::<M>()
            .one(db)
            .await
            .map_err(ParadeDbError::from)
    }
}

/// Extension trait adding ParadeDB BM25 scoring, highlighting snippets, opt-in `pdb.all()`,
/// and `LIMIT` / fuzzy-highlighting validation to any SeaORM [`Select`].
///
/// # BM25 scores and row visibility
///
/// ParadeDB computes BM25 statistics across every indexed row, including rows hidden by
/// PostgreSQL Row-Level Security or application-level tenant filters, and dead rows until
/// `VACUUM`. Return scores only when exposing whole-index corpus statistics is acceptable.
///
/// # Execution
///
/// SeaORM [`Select::all`] does not run ParadeDB validation. After adding score or snippet
/// projections, call [`Self::pdb_limit`] / [`Self::pdb_require_limit`], then fetch with
/// [`Self::pdb_all_checked`], [`Self::pdb_into_model_checked`], or [`Self::pdb_checked`].
pub trait ParadeDbSelectExt<E: EntityTrait>: Sized {
    /// Opts into ParadeDB aggregate or Top-K pushdown by adding `"table"."key" @@@ pdb.all()`.
    ///
    /// Ordinary SeaORM aggregates keep their standard SQL unless the caller explicitly adds
    /// `.pdb_all(key)` or another ParadeDB operator.
    fn pdb_all(self, key: E::Column) -> Self;

    /// Adds `pdb.score("table"."key") AS "alias"` to the `SELECT` list.
    ///
    /// Fails with [`ValidationError::MissingParadeDbPredicate`] if no ParadeDB operator is
    /// present on the query yet (add a search filter or `.pdb_all(key)` first).
    fn pdb_select_score(
        self,
        key: E::Column,
        alias: &str,
        visibility: ScoreVisibility,
    ) -> Result<Self, ValidationError>;

    /// Adds `pdb.explain_score("table"."key") AS "alias"` to the `SELECT` list.
    ///
    /// Fails with [`ValidationError::MissingParadeDbPredicate`] if no ParadeDB operator is
    /// present on the query yet. Intended for query tuning only; pair with a small `LIMIT`.
    fn pdb_select_explain_score(self, key: E::Column, alias: &str)
    -> Result<Self, ValidationError>;

    /// Emits `ORDER BY pdb.score("table"."key") DESC`.
    ///
    /// Fails with [`ValidationError::MissingParadeDbPredicate`] if no ParadeDB operator is
    /// present. Follow with an indexed tiebreaker such as `.order_by_asc(Entity::Id)` (or use
    /// [`Self::pdb_order_by_score_desc_with_tiebreak`]) and a `.limit(...)`.
    fn pdb_order_by_score_desc(self, key: E::Column) -> Result<Self, ValidationError>;

    /// Emits `ORDER BY pdb.score("table"."key") DESC, "table"."tiebreak" ASC`.
    fn pdb_order_by_score_desc_with_tiebreak(
        self,
        key: E::Column,
        tiebreak: E::Column,
        limit: u64,
    ) -> Result<Self, ValidationError>;

    /// Adds `pdb.snippet("table"."col", ...)` to the `SELECT` list.
    ///
    /// Rejects fuzzy queries ([`ValidationError::FuzzyHighlightingUnsupported`]) and queries
    /// without a ParadeDB predicate ([`ValidationError::MissingParadeDbPredicate`]).
    /// Follow with `.limit(...)` and call [`Self::pdb_require_limit`] before execution.
    fn pdb_snippet(self, col: E::Column, opts: SnippetOptions) -> Result<Self, ValidationError>;

    /// Adds `pdb.snippet("table"."col", ...) AS "alias"` to the `SELECT` list.
    fn pdb_snippet_as(
        self,
        col: E::Column,
        alias: &str,
        opts: SnippetOptions,
    ) -> Result<Self, ValidationError>;

    /// Adds `pdb.snippets("table"."col", ...)` to the `SELECT` list.
    fn pdb_snippets(self, col: E::Column, opts: SnippetsOptions) -> Result<Self, ValidationError>;

    /// Adds `pdb.snippets("table"."col", ...) AS "alias"` to the `SELECT` list.
    fn pdb_snippets_as(
        self,
        col: E::Column,
        alias: &str,
        opts: SnippetsOptions,
    ) -> Result<Self, ValidationError>;

    /// Adds `pdb.snippet_positions("table"."col", ...)` to the `SELECT` list.
    fn pdb_snippet_positions(
        self,
        col: E::Column,
        opts: SnippetPositionsOptions,
    ) -> Result<Self, ValidationError>;

    /// Adds `pdb.snippet_positions("table"."col", ...) AS "alias"` to the `SELECT` list.
    fn pdb_snippet_positions_as(
        self,
        col: E::Column,
        alias: &str,
        opts: SnippetPositionsOptions,
    ) -> Result<Self, ValidationError>;

    /// Adds `to_jsonb(pdb.snippet_positions(...)) AS "alias"` so drivers can decode the
    /// 2-D integer array as JSON.
    fn pdb_snippet_positions_json_as(
        self,
        col: E::Column,
        alias: &str,
        opts: SnippetPositionsOptions,
    ) -> Result<Self, ValidationError>;

    /// Adds score, snippet, distance, and related projections declared by [`ParadeDbSearchResult`].
    ///
    /// Score and explain-score columns use `key`. Snippet columns use `text_col`.
    /// Snippet positions are selected as `to_jsonb(...)` so they decode as JSON.
    /// A result type that marks `#[paradedb(distance)]` projects the expression supplied via
    /// [`ParadeDbProjection::distance`] (and rejects combining distance with `score` or
    /// `explain_score`).
    fn pdb_project<R: ParadeDbSearchResult>(
        self,
        key: E::Column,
        text_col: E::Column,
        projection: ParadeDbProjection,
    ) -> Result<Self, ValidationError>;

    /// Adds a standalone `pdb.agg($1[, visibility]) AS "alias"` projection.
    ///
    /// Requires a ParadeDB search predicate or `.pdb_all(key)` on the query
    /// ([`ValidationError::MissingParadeDbPredicate`]) and validates that every `pdb.agg`
    /// in the query shares the same visibility mode.
    fn pdb_agg_as(
        self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        alias: &str,
    ) -> Result<Self, ValidationError>;

    /// Adds a standalone filtered `pdb.agg($1[, visibility]) FILTER (WHERE <filter>) AS "alias"`
    /// projection.
    ///
    /// Requires a ParadeDB search predicate or `.pdb_all(key)` on the query
    /// ([`ValidationError::MissingParadeDbPredicate`]) and validates that every `pdb.agg`
    /// in the query shares the same visibility mode.
    fn pdb_agg_filtered_as(
        self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        filter: Expr,
        alias: &str,
    ) -> Result<Self, ValidationError>;

    /// Adds a window facet `pdb.agg('...', ...) OVER () AS "alias"` projection.
    ///
    /// Requires a ParadeDB search predicate or `.pdb_all(key)` on the query
    /// ([`ValidationError::MissingParadeDbPredicate`]) and validates that every `pdb.agg`
    /// in the query shares the same visibility mode.
    fn pdb_agg_over_as(
        self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        alias: &str,
    ) -> Result<Self, ValidationError>;

    /// Adds a filtered window facet
    /// `pdb.agg($1[, visibility]) FILTER (WHERE <filter>) OVER () AS "alias"` projection.
    ///
    /// Requires a ParadeDB search predicate or `.pdb_all(key)` on the query
    /// ([`ValidationError::MissingParadeDbPredicate`]) and validates that every `pdb.agg`
    /// in the query shares the same visibility mode.
    fn pdb_agg_over_filtered_as(
        self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        filter: Expr,
        alias: &str,
    ) -> Result<Self, ValidationError>;

    /// Adds a grouped cross-group facet `pdb.combine_agg(pdb.agg(...)) OVER () AS "alias"`.
    ///
    /// Requires a ParadeDB search predicate or `.pdb_all(key)` on the query
    /// ([`ValidationError::MissingParadeDbPredicate`]), rejects `filter` JSON aggregates
    /// ([`ValidationError::CombineAggRejectsFilter`]), and rejects mixed visibility modes
    /// ([`ValidationError::MixedAggregateVisibility`]).
    fn pdb_combine_agg_over_as(
        self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        alias: &str,
    ) -> Result<Self, ValidationError>;

    /// Adds a filtered grouped cross-group facet
    /// `pdb.combine_agg(pdb.agg(...) [FILTER (WHERE inner)]) [FILTER (WHERE outer)] OVER () AS "alias"`.
    ///
    /// Supports attaching an optional SQL `FILTER (WHERE ...)` clause to the inner
    /// `pdb.agg(...)`, the outer `pdb.combine_agg(...)`, or both.
    fn pdb_combine_agg_over_filtered_as(
        self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        inner_filter: Option<Expr>,
        outer_filter: Option<Expr>,
        alias: &str,
    ) -> Result<Self, ValidationError>;

    /// Adds a vector distance expression `("table"."col" <op> rhs) AS "alias"` to the `SELECT` list.
    ///
    /// Rejects mixing with `pdb.score(...)` ([`ValidationError::ScoreAndVectorOrderUnsupported`]).
    fn pdb_select_distance(
        self,
        col: E::Column,
        metric: VectorMetric,
        rhs: impl IntoPdbVector,
        alias: &str,
    ) -> Result<Self, ValidationError>;

    /// Emits `ORDER BY ("table"."col" <op> rhs) ASC NULLS LAST, "table"."tiebreak" ASC LIMIT <limit>`.
    ///
    /// ParadeDB uses the vector index only when `ORDER BY <distance> ... LIMIT <k>` is present,
    /// so `limit` is required (`limit == 0` returns [`ValidationError::MissingVectorLimit`]).
    /// Requires an indexed tiebreaker column (such as the table's primary key `id`), matching
    /// score Top-K ordering. Rejects mixing with `pdb.score(...)`
    /// ([`ValidationError::ScoreAndVectorOrderUnsupported`]) and `WHERE` distance predicates
    /// ([`ValidationError::WhereVectorDistanceUnsupported`]).
    fn pdb_order_by_distance(
        self,
        col: E::Column,
        metric: VectorMetric,
        rhs: impl IntoPdbVector,
        tiebreak: E::Column,
        limit: u64,
    ) -> Result<Self, ValidationError>;

    /// Emits `ORDER BY ("table"."col" <op> rhs) ASC NULLS LAST, <tiebreaks ASC...> LIMIT <limit>`.
    ///
    /// Requires `limit >= 1` ([`ValidationError::MissingVectorLimit`]) and between 1 and 4
    /// indexed tiebreaker columns, rejects score+vector combinations, and rejects `WHERE`
    /// distance predicates.
    fn pdb_order_by_distance_with_tiebreaks<I>(
        self,
        col: E::Column,
        metric: VectorMetric,
        rhs: impl IntoPdbVector,
        tiebreaks: I,
        limit: u64,
    ) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = E::Column>;

    /// Wraps this Top-K vector query in an outer `SELECT * FROM (...) AS "pdb_vector_candidates"`
    /// query that filters `"distance_alias" < max_distance` (or `<=` when `inclusive`) and
    /// re-applies `ORDER BY "distance_alias" ASC`.
    ///
    /// ParadeDB does not push distance predicates in `WHERE` into the vector index. Take Top-K
    /// first via [`Self::pdb_order_by_distance`] or [`Self::pdb_unfiltered_ann`], then wrap
    /// with this helper.
    fn pdb_filter_distance_threshold(
        self,
        distance_alias: &str,
        max_distance: f64,
        inclusive: bool,
    ) -> Result<SelectStatement, ValidationError>;

    /// Appends field Top-K `ORDER BY` columns and enforces ParadeDB's maximum of
    /// [`crate::vector::MAX_FIELD_TOP_K_KEYS`] (3) columns via [`validate_field_top_k_keys`].
    fn pdb_order_by_top_k<I>(self, cols: I) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = (E::Column, Order)>;

    /// Configures an unfiltered nearest-neighbor (ANN) query in either
    /// [`UnfilteredAnnShape::NoWhere`] or [`UnfilteredAnnShape::PdbAll`] shape.
    fn pdb_unfiltered_ann(
        self,
        col: E::Column,
        metric: VectorMetric,
        rhs: impl IntoPdbVector,
        key: E::Column,
        shape: UnfilteredAnnShape,
        limit: u64,
    ) -> Result<Self, ValidationError>;

    /// Validates a row-returning ParadeDB join query: requires a `JOIN` clause, a ParadeDB
    /// search predicate (each scored table must carry its own ParadeDB predicate), and a
    /// top-level `LIMIT`, and rejects score+vector or `WHERE` distance predicates.
    fn pdb_join_require_limit(self) -> Result<Self, ValidationError>;

    /// Validates this SeaORM `Select` against a [`JoinPushdown`] descriptor.
    fn pdb_join_validate(self, pushdown: &JoinPushdown) -> Result<Self, ValidationError>;

    /// Sets a top-level `LIMIT` and then runs [`Self::pdb_require_limit`].
    fn pdb_limit(self, n: u64) -> Result<Self, ValidationError>;

    /// Validates that this query has a top-level `LIMIT` when using scoring or snippets,
    /// a ParadeDB predicate when using those features, and does not combine snippets with
    /// fuzzy search.
    fn pdb_require_limit(self) -> Result<Self, ValidationError>;

    /// Validates ParadeDB query rules and returns a fetch wrapper that re-checks them.
    fn pdb_checked(self) -> Result<ParadeDbCheckedSelect<E>, ValidationError>;

    /// Validates scoring/snippet/`LIMIT` rules, then loads every matching model.
    fn pdb_all_checked<C: ConnectionTrait>(
        self,
        db: &C,
    ) -> impl std::future::Future<Output = Result<Vec<E::Model>, ParadeDbError>> + Send
    where
        E::Model: Send;

    /// Validates scoring/snippet/`LIMIT` rules, then loads every matching custom result.
    fn pdb_into_model_checked<C, M>(
        self,
        db: &C,
    ) -> impl std::future::Future<Output = Result<Vec<M>, ParadeDbError>> + Send
    where
        C: ConnectionTrait,
        M: FromQueryResult + Send;

    /// Validates scoring/snippet/`LIMIT` rules, then loads at most one matching model.
    fn pdb_one_checked<C: ConnectionTrait>(
        self,
        db: &C,
    ) -> impl std::future::Future<Output = Result<Option<E::Model>, ParadeDbError>> + Send
    where
        E::Model: Send;

    /// Validates scoring/snippet/`LIMIT` rules, then loads at most one matching custom result.
    fn pdb_into_model_one_checked<C, M>(
        self,
        db: &C,
    ) -> impl std::future::Future<Output = Result<Option<M>, ParadeDbError>> + Send
    where
        C: ConnectionTrait,
        M: FromQueryResult + Send;

    /// Applies `OFFSET` after validating it does not exceed [`DEFAULT_MAX_TOP_K_OFFSET`] (1000).
    fn pdb_offset_checked(self, offset: u64) -> Result<Self, ValidationError>;

    /// Applies `OFFSET` after validating it does not exceed `max_offset`.
    fn pdb_offset_with_cap(self, offset: u64, max_offset: u64) -> Result<Self, ValidationError>;

    /// Applies a [`SearchAfter`] keyset pagination `WHERE` predicate that preserves Top-K pushdown.
    fn pdb_search_after(self, after: &SearchAfter) -> Result<Self, ValidationError>;

    /// Automatically ANDs a partial index's `WHERE` predicate onto this query.
    fn pdb_partial(self, predicate: &PartialIndexPredicate) -> Self;

    /// Adds a single-level `OR` multi-field search predicate via [`search::multi_match`].
    fn pdb_multi_match<I>(
        self,
        fields: I,
        text: impl Into<String>,
        options: MultiMatchOptions,
    ) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = E::Column>;

    /// Adds an autocomplete predicate via [`search::autocomplete`].
    fn pdb_autocomplete(
        self,
        col: E::Column,
        prefix: impl Into<String>,
        options: AutocompleteOptions,
    ) -> Result<Self, ValidationError>;

    /// Adds a structured [`BooleanQuery`] (`must` / `should` / `must_not`) predicate.
    fn pdb_boolean(self, query: BooleanQuery) -> Result<Self, ValidationError>;

    /// Projects all `pdb.agg(...) FILTER (WHERE ...)` buckets from a [`FiltersAgg`].
    fn pdb_filters_agg(self, filters: &FiltersAgg) -> Result<Self, ValidationError>;

    /// Executes this aggregate query and decodes the facet column `alias` into a typed facet struct `T`.
    fn pdb_facets<C, T>(
        self,
        db: &C,
        alias: &str,
    ) -> impl std::future::Future<Output = Result<Option<T>, ParadeDbError>> + Send
    where
        C: ConnectionTrait + Sync,
        T: DeserializeOwned + Send;

    /// Emits a SQL `JOIN` (`INNER`, `LEFT`, `RIGHT`, `FULL`, `CROSS`) with an explicit `LIMIT`
    /// so ParadeDB join pushdown requirements are satisfied.
    fn pdb_join(
        self,
        join_type: JoinType,
        target_table: impl IntoTableRef,
        on_expr: Expr,
        limit: u64,
    ) -> Result<Self, ValidationError>;
}

fn ensure_score_ready<E: EntityTrait>(
    select: &mut Select<E>,
    alias: Option<&str>,
) -> Result<(), ValidationError> {
    if let Some(alias) = alias {
        validate_result_alias(alias)?;
    }
    validate_select_for_score(QuerySelect::query(select))
}

fn ensure_snippet_ready<E: EntityTrait>(
    select: &mut Select<E>,
    alias: Option<&str>,
) -> Result<(), ValidationError> {
    if let Some(alias) = alias {
        validate_result_alias(alias)?;
    }
    validate_select_for_snippet(QuerySelect::query(select))
}

impl<E: EntityTrait> ParadeDbSelectExt<E> for Select<E> {
    fn pdb_all(self, key: E::Column) -> Self {
        self.filter(key.pdb_search(search::all()))
    }

    fn pdb_select_score(
        mut self,
        key: E::Column,
        alias: &str,
        visibility: ScoreVisibility,
    ) -> Result<Self, ValidationError> {
        let expr = search::score_with_visibility((key.entity_name(), key), visibility)?;
        ensure_score_ready(&mut self, Some(alias))?;
        Ok(self.expr_as(expr, alias))
    }

    fn pdb_select_explain_score(
        mut self,
        key: E::Column,
        alias: &str,
    ) -> Result<Self, ValidationError> {
        ensure_score_ready(&mut self, Some(alias))?;
        let expr = search::explain_score((key.entity_name(), key));
        Ok(self.expr_as(expr, alias))
    }

    fn pdb_order_by_score_desc(mut self, key: E::Column) -> Result<Self, ValidationError> {
        ensure_score_ready(&mut self, None)?;
        Ok(self.order_by_desc(search::score((key.entity_name(), key))))
    }

    fn pdb_order_by_score_desc_with_tiebreak(
        mut self,
        key: E::Column,
        tiebreak: E::Column,
        limit: u64,
    ) -> Result<Self, ValidationError> {
        if limit == 0 {
            return Err(ValidationError::MissingLimit {
                context: "pdb_order_by_score_desc_with_tiebreak requires limit >= 1",
            });
        }
        ensure_score_ready(&mut self, None)?;
        Ok(self
            .order_by_desc(search::score((key.entity_name(), key)))
            .order_by_asc(tiebreak)
            .limit(limit))
    }

    fn pdb_snippet(
        mut self,
        col: E::Column,
        opts: SnippetOptions,
    ) -> Result<Self, ValidationError> {
        ensure_snippet_ready(&mut self, None)?;
        let expr = search::snippet((col.entity_name(), col), opts)?;
        Ok(self.expr(expr))
    }

    fn pdb_snippet_as(
        mut self,
        col: E::Column,
        alias: &str,
        opts: SnippetOptions,
    ) -> Result<Self, ValidationError> {
        ensure_snippet_ready(&mut self, Some(alias))?;
        let expr = search::snippet((col.entity_name(), col), opts)?;
        Ok(self.expr_as(expr, alias))
    }

    fn pdb_snippets(
        mut self,
        col: E::Column,
        opts: SnippetsOptions,
    ) -> Result<Self, ValidationError> {
        ensure_snippet_ready(&mut self, None)?;
        let expr = search::snippets((col.entity_name(), col), opts)?;
        Ok(self.expr(expr))
    }

    fn pdb_snippets_as(
        mut self,
        col: E::Column,
        alias: &str,
        opts: SnippetsOptions,
    ) -> Result<Self, ValidationError> {
        ensure_snippet_ready(&mut self, Some(alias))?;
        let expr = search::snippets((col.entity_name(), col), opts)?;
        Ok(self.expr_as(expr, alias))
    }

    fn pdb_snippet_positions(
        mut self,
        col: E::Column,
        opts: SnippetPositionsOptions,
    ) -> Result<Self, ValidationError> {
        ensure_snippet_ready(&mut self, None)?;
        let expr = search::snippet_positions((col.entity_name(), col), opts)?;
        Ok(self.expr(expr))
    }

    fn pdb_snippet_positions_as(
        mut self,
        col: E::Column,
        alias: &str,
        opts: SnippetPositionsOptions,
    ) -> Result<Self, ValidationError> {
        ensure_snippet_ready(&mut self, Some(alias))?;
        let expr = search::snippet_positions((col.entity_name(), col), opts)?;
        Ok(self.expr_as(expr, alias))
    }

    fn pdb_snippet_positions_json_as(
        mut self,
        col: E::Column,
        alias: &str,
        opts: SnippetPositionsOptions,
    ) -> Result<Self, ValidationError> {
        ensure_snippet_ready(&mut self, Some(alias))?;
        let expr = search::snippet_positions_json_expr(Expr::col((col.entity_name(), col)), opts)?;
        Ok(self.expr_as(expr, alias))
    }

    fn pdb_project<R: ParadeDbSearchResult>(
        mut self,
        key: E::Column,
        text_col: E::Column,
        projection: ParadeDbProjection,
    ) -> Result<Self, ValidationError> {
        if let Some(alias) = R::pdb_distance_alias() {
            if R::pdb_score_alias().is_some() || R::pdb_explain_score_alias().is_some() {
                return Err(ValidationError::ScoreAndVectorOrderUnsupported);
            }
            let dist_expr = projection
                .distance
                .ok_or(ValidationError::UnsupportedSearchProjection("distance"))?;
            validate_result_alias(alias)?;
            self = self.expr_as(dist_expr, alias);
            validate_no_score_and_vector(QuerySelect::query(&mut self))?;
        }
        if let Some(alias) = R::pdb_score_alias() {
            self = self.pdb_select_score(key, alias, projection.score_visibility)?;
        }
        if let Some(alias) = R::pdb_explain_score_alias() {
            self = self.pdb_select_explain_score(key, alias)?;
        }
        if let Some(alias) = R::pdb_snippet_alias() {
            self = self.pdb_snippet_as(text_col, alias, projection.snippet)?;
        }
        if let Some(alias) = R::pdb_snippets_alias() {
            self = self.pdb_snippets_as(text_col, alias, projection.snippets)?;
        }
        if let Some(alias) = R::pdb_snippet_positions_alias() {
            self =
                self.pdb_snippet_positions_json_as(text_col, alias, projection.snippet_positions)?;
        }
        Ok(self)
    }

    fn pdb_agg_as(
        mut self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        alias: &str,
    ) -> Result<Self, ValidationError> {
        validate_result_alias(alias)?;
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        let expr = search::try_agg(spec, visibility)?.try_into_expr()?;
        self = self.expr_as(expr, alias);
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_agg_filtered_as(
        mut self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        filter: Expr,
        alias: &str,
    ) -> Result<Self, ValidationError> {
        validate_result_alias(alias)?;
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        let expr = search::try_agg(spec, visibility)?
            .filter(filter)
            .try_into_expr()?;
        self = self.expr_as(expr, alias);
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_agg_over_as(
        mut self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        alias: &str,
    ) -> Result<Self, ValidationError> {
        validate_result_alias(alias)?;
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        let expr = search::try_agg(spec, visibility)?.try_over()?;
        self = self.expr_as(expr, alias);
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_agg_over_filtered_as(
        mut self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        filter: Expr,
        alias: &str,
    ) -> Result<Self, ValidationError> {
        validate_result_alias(alias)?;
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        let expr = search::try_agg(spec, visibility)?
            .filter(filter)
            .try_over()?;
        self = self.expr_as(expr, alias);
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_combine_agg_over_as(
        self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        alias: &str,
    ) -> Result<Self, ValidationError> {
        self.pdb_combine_agg_over_filtered_as(spec, visibility, None, None, alias)
    }

    fn pdb_combine_agg_over_filtered_as(
        mut self,
        spec: impl Into<Agg>,
        visibility: AggregateVisibility,
        inner_filter: Option<Expr>,
        outer_filter: Option<Expr>,
        alias: &str,
    ) -> Result<Self, ValidationError> {
        validate_result_alias(alias)?;
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        let mut inner = search::try_agg(spec, visibility)?;
        if let Some(cond) = inner_filter {
            inner = inner.filter(cond);
        }
        let mut combined = search::combine_agg(inner)?;
        if let Some(cond) = outer_filter {
            combined = combined.filter(cond);
        }
        let expr = combined.try_over()?;
        self = self.expr_as(expr, alias);
        validate_select_for_agg(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_select_distance(
        mut self,
        col: E::Column,
        metric: VectorMetric,
        rhs: impl IntoPdbVector,
        alias: &str,
    ) -> Result<Self, ValidationError> {
        validate_result_alias(alias)?;
        let expr = vector::distance((col.entity_name(), col), metric, rhs)?;
        self = self.expr_as(expr, alias);
        validate_no_score_and_vector(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_order_by_distance(
        self,
        col: E::Column,
        metric: VectorMetric,
        rhs: impl IntoPdbVector,
        tiebreak: E::Column,
        limit: u64,
    ) -> Result<Self, ValidationError> {
        self.pdb_order_by_distance_with_tiebreaks(col, metric, rhs, [tiebreak], limit)
    }

    fn pdb_order_by_distance_with_tiebreaks<I>(
        mut self,
        col: E::Column,
        metric: VectorMetric,
        rhs: impl IntoPdbVector,
        tiebreaks: I,
        limit: u64,
    ) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = E::Column>,
    {
        if limit == 0 {
            return Err(ValidationError::MissingVectorLimit);
        }
        let tiebreaks: Vec<E::Column> = tiebreaks.into_iter().collect();
        if tiebreaks.is_empty() {
            return Err(ValidationError::InvalidVectorOrder(
                "vector distance ORDER BY requires at least one indexed tiebreaker column (such as id)"
                    .into(),
            ));
        }
        if tiebreaks.len() > MAX_VECTOR_TIEBREAKERS {
            return Err(ValidationError::TooManyVectorTiebreakers {
                count: tiebreaks.len(),
                max: MAX_VECTOR_TIEBREAKERS,
            });
        }
        validate_no_where_vector_distance(QuerySelect::query(&mut self))?;
        let dist = vector::distance((col.entity_name(), col), metric, rhs)?;
        self = self.order_by_with_nulls(dist, Order::Asc, NullOrdering::Last);
        for tb in tiebreaks {
            self = self.order_by_asc(tb);
        }
        self = self.limit(limit);
        validate_no_score_and_vector(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_filter_distance_threshold(
        self,
        distance_alias: &str,
        max_distance: f64,
        inclusive: bool,
    ) -> Result<SelectStatement, ValidationError> {
        vector::filter_distance_threshold(
            self.into_query(),
            distance_alias,
            max_distance,
            inclusive,
        )
    }

    fn pdb_order_by_top_k<I>(mut self, cols: I) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = (E::Column, Order)>,
    {
        let cols: Vec<(E::Column, Order)> = cols.into_iter().collect();
        validate_field_top_k_keys(cols.len())?;
        for (col, order) in cols {
            self = self.order_by(col, order);
        }
        Ok(self)
    }

    fn pdb_unfiltered_ann(
        mut self,
        col: E::Column,
        metric: VectorMetric,
        rhs: impl IntoPdbVector,
        key: E::Column,
        shape: UnfilteredAnnShape,
        limit: u64,
    ) -> Result<Self, ValidationError> {
        if limit == 0 {
            return Err(ValidationError::MissingVectorLimit);
        }
        if shape == UnfilteredAnnShape::NoWhere
            && vector::select_has_where(QuerySelect::query(&mut self))
        {
            return Err(ValidationError::InvalidVectorOrder(
                "UnfilteredAnnShape::NoWhere requires a query with no existing WHERE clause".into(),
            ));
        }
        if shape == UnfilteredAnnShape::PdbAll {
            self = self.pdb_all(key);
        }
        self = self.pdb_order_by_distance_with_tiebreaks(col, metric, rhs, [key], limit)?;
        self.pdb_require_limit()
    }

    fn pdb_join_require_limit(mut self) -> Result<Self, ValidationError> {
        join::require_limit(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_join_validate(mut self, pushdown: &JoinPushdown) -> Result<Self, ValidationError> {
        pushdown.validate_select(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_limit(self, n: u64) -> Result<Self, ValidationError> {
        self.limit(n).pdb_require_limit()
    }

    fn pdb_require_limit(mut self) -> Result<Self, ValidationError> {
        validate_select_limit(QuerySelect::query(&mut self))?;
        Ok(self)
    }

    fn pdb_checked(self) -> Result<ParadeDbCheckedSelect<E>, ValidationError> {
        Ok(ParadeDbCheckedSelect {
            select: self.pdb_require_limit()?,
        })
    }

    async fn pdb_all_checked<C: ConnectionTrait>(
        self,
        db: &C,
    ) -> Result<Vec<E::Model>, ParadeDbError>
    where
        E::Model: Send,
    {
        self.pdb_checked()?.all(db).await
    }

    async fn pdb_into_model_checked<C, M>(self, db: &C) -> Result<Vec<M>, ParadeDbError>
    where
        C: ConnectionTrait,
        M: FromQueryResult + Send,
    {
        self.pdb_checked()?.into_model(db).await
    }

    async fn pdb_one_checked<C: ConnectionTrait>(
        self,
        db: &C,
    ) -> Result<Option<E::Model>, ParadeDbError>
    where
        E::Model: Send,
    {
        self.pdb_checked()?.one(db).await
    }

    async fn pdb_into_model_one_checked<C, M>(self, db: &C) -> Result<Option<M>, ParadeDbError>
    where
        C: ConnectionTrait,
        M: FromQueryResult + Send,
    {
        self.pdb_checked()?.into_model_one(db).await
    }

    fn pdb_offset_checked(self, offset: u64) -> Result<Self, ValidationError> {
        self.pdb_offset_with_cap(offset, DEFAULT_MAX_TOP_K_OFFSET)
    }

    fn pdb_offset_with_cap(self, offset: u64, max_offset: u64) -> Result<Self, ValidationError> {
        validate_offset(offset, max_offset)?;
        Ok(self.offset(offset))
    }

    fn pdb_search_after(self, after: &SearchAfter) -> Result<Self, ValidationError> {
        let pred = after.to_expr()?;
        Ok(self.filter(pred))
    }

    fn pdb_partial(self, predicate: &PartialIndexPredicate) -> Self {
        self.filter(predicate.condition())
    }

    fn pdb_multi_match<I>(
        self,
        fields: I,
        text: impl Into<String>,
        options: MultiMatchOptions,
    ) -> Result<Self, ValidationError>
    where
        I: IntoIterator<Item = E::Column>,
    {
        let cols: Vec<_> = fields.into_iter().map(|c| (c.entity_name(), c)).collect();
        let pred = search::multi_match(cols, text, options)?;
        Ok(self.filter(pred))
    }

    fn pdb_autocomplete(
        self,
        col: E::Column,
        prefix: impl Into<String>,
        options: AutocompleteOptions,
    ) -> Result<Self, ValidationError> {
        let pred = search::autocomplete((col.entity_name(), col), prefix, options)?;
        Ok(self.filter(pred))
    }

    fn pdb_boolean(self, query: BooleanQuery) -> Result<Self, ValidationError> {
        let pred = query.build()?;
        Ok(self.filter(pred))
    }

    fn pdb_filters_agg(mut self, filters: &FiltersAgg) -> Result<Self, ValidationError> {
        for (alias, expr) in filters.to_select_exprs()? {
            validate_result_alias(&alias)?;
            self = self.expr_as(expr, alias);
        }
        Ok(self)
    }

    async fn pdb_facets<C, T>(self, db: &C, alias: &str) -> Result<Option<T>, ParadeDbError>
    where
        C: ConnectionTrait + Sync,
        T: DeserializeOwned + Send,
    {
        let row = self.into_json().one(db).await?;
        let Some(obj) = row else {
            return Ok(None);
        };
        let Some(val) = obj.get(alias) else {
            return Ok(None);
        };
        decode_facet(val).map(Some)
    }

    fn pdb_join(
        mut self,
        join_type: JoinType,
        target_table: impl IntoTableRef,
        on_expr: Expr,
        limit: u64,
    ) -> Result<Self, ValidationError> {
        if limit == 0 {
            return Err(ValidationError::MissingLimit {
                context: "pdb_join requires limit >= 1",
            });
        }
        let sq_join = match join_type {
            JoinType::Inner => SqJoinType::InnerJoin,
            JoinType::Left => SqJoinType::LeftJoin,
            JoinType::Right => SqJoinType::RightJoin,
            JoinType::Full => SqJoinType::FullOuterJoin,
            JoinType::Cross => SqJoinType::CrossJoin,
            JoinType::Semi | JoinType::Anti => {
                return Err(ValidationError::InvalidJoinConfig("use join::semi_in / semi_exists / anti_not_in / anti_not_exists for semi and anti joins".to_string()));
            }
        };
        QuerySelect::query(&mut self).join(sq_join, target_table, on_expr);
        Ok(self.limit(limit))
    }
}

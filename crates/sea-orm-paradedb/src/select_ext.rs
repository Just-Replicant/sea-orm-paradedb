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
//!     .pdb_select_score(mock_items::Column::Id, "score")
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
    QuerySelect, Select,
};
use sea_query::Expr;

use crate::column_ext::ParadeDbColumnExt;
use crate::error::{ParadeDbError, ValidationError};
use crate::search::{
    self, SnippetOptions, SnippetPositionsOptions, SnippetsOptions, validate_result_alias,
    validate_select_for_score, validate_select_for_snippet, validate_select_limit,
};
use crate::search_result::{ParadeDbProjection, ParadeDbSearchResult};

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
    fn pdb_select_score(self, key: E::Column, alias: &str) -> Result<Self, ValidationError>;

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

    /// Adds score, snippet, and related projections declared by [`ParadeDbSearchResult`].
    ///
    /// Score and explain-score columns use `key`. Snippet columns use `text_col`.
    /// Snippet positions are selected as `to_jsonb(...)` so they decode as JSON.
    /// A result type that marks `#[paradedb(distance)]` is rejected until vector
    /// search ships in 0.2.0.
    fn pdb_project<R: ParadeDbSearchResult>(
        self,
        key: E::Column,
        text_col: E::Column,
        projection: ParadeDbProjection,
    ) -> Result<Self, ValidationError>;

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

    fn pdb_select_score(mut self, key: E::Column, alias: &str) -> Result<Self, ValidationError> {
        ensure_score_ready(&mut self, Some(alias))?;
        let expr = search::score((key.entity_name(), key));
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
    ) -> Result<Self, ValidationError> {
        ensure_score_ready(&mut self, None)?;
        Ok(self
            .order_by_desc(search::score((key.entity_name(), key)))
            .order_by_asc(tiebreak))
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
        if R::pdb_distance_alias().is_some() {
            return Err(ValidationError::UnsupportedSearchProjection("distance"));
        }
        if let Some(alias) = R::pdb_score_alias() {
            self = self.pdb_select_score(key, alias)?;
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
}

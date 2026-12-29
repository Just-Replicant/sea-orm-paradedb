//! SeaORM `ColumnTrait` and `EntityTrait` extension traits for ParadeDB lexical search.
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
//!         pub rating: i32,
//!     }
//!     #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
//!     pub enum Relation {}
//!     impl ActiveModelBehavior for ActiveModel {}
//! }
//!
//! let sql = mock_items::Entity::find()
//!     .filter(mock_items::Column::Description.pdb_match_any("running shoes"))
//!     .filter(mock_items::Column::Rating.pdb_term_set([4_i32, 5_i32]))
//!     .build(DbBackend::Postgres)
//!     .sql;
//! assert!(sql.contains("|||"));
//! assert!(sql.contains("pdb.term_set"));
//! ```

use sea_orm::{ColumnTrait, EntityTrait};
use sea_query::{Expr, Value};
use sea_query_paradedb::hybrid::{self, RrfBuilder};
use sea_query_paradedb::vector::IntoPdbVector;

use crate::error::ValidationError;
use crate::expr::{IntoPdbRhs, IntoPdbTermSet, ParadeDbExpr};
use crate::hybrid::LinearFusionBuilder;
use crate::query::PdbQuery;
use crate::search::{self, MoreLikeThisOptions};
use crate::select_ext::ParadeDbCheckedSelect;

/// Extension trait adding ParadeDB lexical search operators to any SeaORM [`ColumnTrait`].
///
/// Works directly inside `Entity::find().filter(...)`.
pub trait ParadeDbColumnExt: ColumnTrait {
    /// Emits `"table"."col" @@@ query` for any [`PdbQuery`]
    /// (such as `search::all()`, `search::parse(...)`, `search::regex(...)`, or a [`crate::proximity::ProximityExpr`]).
    fn pdb_search(&self, query: impl Into<PdbQuery>) -> Expr {
        Expr::col((self.entity_name(), *self)).pdb_search(query)
    }

    /// Emits `"table"."col" ||| rhs` (tokenized match disjunction: any token).
    fn pdb_match_any(&self, rhs: impl IntoPdbRhs) -> Expr {
        Expr::col((self.entity_name(), *self)).pdb_match_any(rhs)
    }

    /// Emits `"table"."col" &&& rhs` (tokenized match conjunction: all tokens).
    fn pdb_match_all(&self, rhs: impl IntoPdbRhs) -> Expr {
        Expr::col((self.entity_name(), *self)).pdb_match_all(rhs)
    }

    /// Emits `"table"."col" === rhs` (exact finalized token or scalar match).
    ///
    /// Numeric arrays are not valid `===` right-hand sides. Use [`Self::pdb_term_set`]
    /// for `int4[]` / `int8[]` membership.
    fn pdb_term(&self, rhs: impl IntoPdbRhs) -> Expr {
        Expr::col((self.entity_name(), *self)).pdb_term(rhs)
    }

    /// Emits `"table"."col" @@@ pdb.term_set($1)` (exact match against any value in the array).
    ///
    /// Works for both text and numeric arrays. Empty arrays bind cleanly and match 0 rows.
    fn pdb_term_set(&self, values: impl IntoPdbTermSet) -> Expr {
        Expr::col((self.entity_name(), *self)).pdb_term_set(values)
    }

    /// Emits `"table"."col" ### rhs` (ordered phrase match).
    fn pdb_phrase(&self, rhs: impl IntoPdbRhs) -> Expr {
        Expr::col((self.entity_name(), *self)).pdb_phrase(rhs)
    }

    /// Casts this column to an aliased indexed field: `"table"."col"::pdb.alias('<alias>')`.
    fn pdb_alias(&self, alias: &str) -> Result<Expr, ValidationError> {
        Expr::col((self.entity_name(), *self)).pdb_alias(alias)
    }

    /// Emits `"table"."key" @@@ pdb.more_like_this(id, ...)` where `self` is the unique key column.
    fn pdb_more_like_this_id<V: Into<Value>>(
        &self,
        id: V,
        opts: MoreLikeThisOptions,
    ) -> Result<Expr, ValidationError> {
        Expr::col((self.entity_name(), *self)).pdb_more_like_this_id(id, opts)
    }

    /// Emits `"table"."key" @@@ pdb.more_like_this(doc_json, ...)` where `self` is the unique key column.
    fn pdb_more_like_this_doc(
        &self,
        doc: &serde_json::Value,
        opts: MoreLikeThisOptions,
    ) -> Result<Expr, ValidationError> {
        Expr::col((self.entity_name(), *self)).pdb_more_like_this_doc(doc, opts)
    }

    /// Emits `("table"."col" <-> rhs)` (Euclidean / L2 vector distance).
    ///
    /// Bare `Vec<f32>` / slices cast to `::pdb.vector`; wrap with [`crate::vector::PgVector`]
    /// or [`crate::vector::pgvector_rhs`] for `pgvector` columns.
    ///
    /// # Panics
    ///
    /// Panics if `rhs` is empty, exceeds 16,000 dimensions, or contains NaN/infinity.
    /// Prefer [`Self::try_l2_distance`] at API boundaries.
    fn l2_distance(&self, rhs: impl IntoPdbVector) -> Expr {
        Expr::col((self.entity_name(), *self)).l2_distance(rhs)
    }

    /// Emits `("table"."col" <=> rhs)` (cosine vector distance).
    ///
    /// Bare `Vec<f32>` / slices cast to `::pdb.vector`; wrap with [`crate::vector::PgVector`]
    /// or [`crate::vector::pgvector_rhs`] for `pgvector` columns.
    ///
    /// # Panics
    ///
    /// Panics if `rhs` is empty, exceeds 16,000 dimensions, or contains NaN/infinity.
    /// Prefer [`Self::try_cosine_distance`] at API boundaries.
    fn cosine_distance(&self, rhs: impl IntoPdbVector) -> Expr {
        Expr::col((self.entity_name(), *self)).cosine_distance(rhs)
    }

    /// Emits `("table"."col" <#> rhs)` (negative inner product vector distance).
    ///
    /// Bare `Vec<f32>` / slices cast to `::pdb.vector`; wrap with [`crate::vector::PgVector`]
    /// or [`crate::vector::pgvector_rhs`] for `pgvector` columns.
    ///
    /// # Panics
    ///
    /// Panics if `rhs` is empty, exceeds 16,000 dimensions, or contains NaN/infinity.
    /// Prefer [`Self::try_inner_product`] at API boundaries.
    fn inner_product(&self, rhs: impl IntoPdbVector) -> Expr {
        Expr::col((self.entity_name(), *self)).inner_product(rhs)
    }

    /// Fallible version of [`Self::l2_distance`] (preferred at API boundaries).
    fn try_l2_distance(&self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError> {
        Expr::col((self.entity_name(), *self)).try_l2_distance(rhs)
    }

    /// Fallible version of [`Self::cosine_distance`] (preferred at API boundaries).
    fn try_cosine_distance(&self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError> {
        Expr::col((self.entity_name(), *self)).try_cosine_distance(rhs)
    }

    /// Fallible version of [`Self::inner_product`] (preferred at API boundaries).
    fn try_inner_product(&self, rhs: impl IntoPdbVector) -> Result<Expr, ValidationError> {
        Expr::col((self.entity_name(), *self)).try_inner_product(rhs)
    }
}

impl<T: ColumnTrait> ParadeDbColumnExt for T {}

/// Extension trait adding table-level `@@@` search predicates to SeaORM [`EntityTrait`].
///
/// Emits `"table" @@@ query`, which ParadeDB supports for `pdb.parse(...)` and `pdb.all()`.
/// Schema-qualified entities emit `"schema"."table" @@@ query`.
pub trait ParadeDbEntityExt: EntityTrait {
    /// Emits `"table" @@@ query`, qualified with `schema_name` when the entity sets one.
    fn pdb_search(query: impl Into<PdbQuery>) -> Expr {
        search::table_search(Self::default().table_ref(), query)
    }

    /// Starts a checked [`ParadeDbCheckedSelect`] for this entity so scoring, snippet,
    /// and `LIMIT` rules are validated automatically before execution.
    fn find_checked() -> ParadeDbCheckedSelect<Self> {
        ParadeDbCheckedSelect::new(Self::find())
    }

    /// Starts a hybrid [`RrfBuilder`] pre-configured with this entity's table.
    fn pdb_rrf() -> RrfBuilder {
        hybrid::rrf().from(Self::default().table_ref())
    }

    /// Starts a hybrid [`LinearFusionBuilder`] pre-configured with this entity's table.
    fn pdb_linear() -> LinearFusionBuilder {
        hybrid::linear().from(Self::default().table_ref())
    }
}

impl<E: EntityTrait> ParadeDbEntityExt for E {}

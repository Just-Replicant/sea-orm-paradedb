//! Mapping helpers for ParadeDB score, snippet, and distance result columns.
//!
//! ```
//! use sea_orm_paradedb::search_result::ParadeDbProjection;
//! use sea_orm_paradedb::search::SnippetOptions;
//!
//! let projection = ParadeDbProjection::default()
//!     .snippet(SnippetOptions::default().start_tag("<mark>").end_tag("</mark>").max_num_chars(120));
//! assert_eq!(projection.snippet.max_num_chars, Some(120));
//! ```
//!
//! Enable the `macros` feature to derive [`ParadeDbSearchResult`] from field attributes.
//! The derive and the trait share the name `ParadeDbSearchResult` and occupy different
//! Rust namespaces, so one import brings both into scope:
//!
//! ```
//! # #[cfg(feature = "macros")] {
//! use sea_orm::FromQueryResult;
//! use sea_orm_paradedb::ParadeDbSearchResult;
//!
//! #[derive(Clone, Debug, FromQueryResult, ParadeDbSearchResult)]
//! struct ItemHit {
//!     id: i32,
//!     #[paradedb(score)]
//!     score: f32,
//!     #[paradedb(snippet)]
//!     snippet: Option<String>,
//! }
//!
//! assert_eq!(ItemHit::pdb_score_alias(), Some("score"));
//! assert_eq!(ItemHit::pdb_snippet_alias(), Some("snippet"));
//! # }
//! ```

use sea_orm::FromQueryResult;

use crate::search::{ScoreVisibility, SnippetOptions, SnippetPositionsOptions, SnippetsOptions};
use sea_query::Expr;

/// Marks a [`FromQueryResult`] type that carries ParadeDB search projections.
///
/// Enable the `macros` feature and use `#[derive(ParadeDbSearchResult)]` to
/// implement this trait from `#[paradedb(score)]` and related field attributes.
/// Pair the derive with [`crate::select_ext::ParadeDbSelectExt::pdb_project`] so
/// the generated aliases are selected automatically.
pub trait ParadeDbSearchResult: FromQueryResult {
    /// Alias of the `pdb.score` column, if the result type selects one.
    fn pdb_score_alias() -> Option<&'static str> {
        None
    }

    /// Alias of the `pdb.explain_score` column, if the result type selects one.
    fn pdb_explain_score_alias() -> Option<&'static str> {
        None
    }

    /// Alias of the `pdb.snippet` column, if the result type selects one.
    fn pdb_snippet_alias() -> Option<&'static str> {
        None
    }

    /// Alias of the `pdb.snippets` column, if the result type selects one.
    fn pdb_snippets_alias() -> Option<&'static str> {
        None
    }

    /// Alias of the `pdb.snippet_positions` / JSON positions column, if selected.
    fn pdb_snippet_positions_alias() -> Option<&'static str> {
        None
    }

    /// Alias of a vector distance column, if the result type selects one.
    fn pdb_distance_alias() -> Option<&'static str> {
        None
    }

    /// Alias of a facet aggregation JSON column (`#[paradedb(facet)]`), if selected.
    fn pdb_facet_alias() -> Option<&'static str> {
        None
    }

    /// Alias of a hybrid RRF score column (`#[paradedb(rrf_score)]`), if selected.
    fn pdb_rrf_score_alias() -> Option<&'static str> {
        None
    }
}

/// Options used by [`crate::select_ext::ParadeDbSelectExt::pdb_project`].
#[derive(Debug, Clone, PartialEq)]
pub struct ParadeDbProjection {
    /// Explicit BM25 score visibility policy for `#[paradedb(score)]` projections.
    pub score_visibility: ScoreVisibility,
    /// Options for `pdb.snippet` when the result type marks a snippet field.
    pub snippet: SnippetOptions,
    /// Options for `pdb.snippets` when the result type marks a snippets field.
    pub snippets: SnippetsOptions,
    /// Options for `pdb.snippet_positions` when the result type marks a positions field.
    pub snippet_positions: SnippetPositionsOptions,
    /// Optional vector distance expression projected when the result type marks `#[paradedb(distance)]`.
    pub distance: Option<Expr>,
}

impl ParadeDbProjection {
    /// Sets snippet highlighting options.
    #[must_use]
    pub fn snippet(mut self, snippet: SnippetOptions) -> Self {
        self.snippet = snippet;
        self
    }

    /// Sets multi-snippet highlighting options.
    #[must_use]
    pub fn snippets(mut self, snippets: SnippetsOptions) -> Self {
        self.snippets = snippets;
        self
    }

    /// Sets snippet-position options.
    #[must_use]
    pub fn snippet_positions(mut self, snippet_positions: SnippetPositionsOptions) -> Self {
        self.snippet_positions = snippet_positions;
        self
    }

    /// Sets the vector distance expression projected for `#[paradedb(distance)]`.
    #[must_use]
    pub fn distance(mut self, distance: Expr) -> Self {
        self.distance = Some(distance);
        self
    }
}

impl Default for ParadeDbProjection {
    fn default() -> Self {
        Self {
            score_visibility: ScoreVisibility::PrivateIndex,
            snippet: SnippetOptions::default(),
            snippets: SnippetsOptions::default(),
            snippet_positions: SnippetPositionsOptions::default(),
            distance: None,
        }
    }
}

impl ParadeDbProjection {
    /// Sets the explicit [`ScoreVisibility`] policy for `#[paradedb(score)]` projections.
    #[must_use]
    pub const fn score_visibility(mut self, visibility: ScoreVisibility) -> Self {
        self.score_visibility = visibility;
        self
    }
}

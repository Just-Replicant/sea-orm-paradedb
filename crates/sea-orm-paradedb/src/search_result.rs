//! Mapping helpers for ParadeDB score, snippet, and distance result columns.

use sea_orm::FromQueryResult;

use crate::search::{SnippetOptions, SnippetPositionsOptions, SnippetsOptions};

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
}

/// Options used by [`crate::select_ext::ParadeDbSelectExt::pdb_project`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParadeDbProjection {
    /// Options for `pdb.snippet` when the result type marks a snippet field.
    pub snippet: SnippetOptions,
    /// Options for `pdb.snippets` when the result type marks a snippets field.
    pub snippets: SnippetsOptions,
    /// Options for `pdb.snippet_positions` when the result type marks a positions field.
    pub snippet_positions: SnippetPositionsOptions,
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
}

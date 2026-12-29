//! Entity-level ParadeDB search defaults and checked-fetch entry points.

pub use crate::column_ext::ParadeDbEntityExt;

/// Compile-time search column defaults derived by `#[derive(ParadeDbEntity)]`.
pub trait ParadeDbEntityDefaults {
    /// Unique key column name passed to `pdb.score(...)` and `pdb.all()`.
    const KEY_COLUMN: &'static str;
    /// Optional default full-text search column.
    const DEFAULT_TEXT_COLUMN: Option<&'static str>;
    /// Optional default vector embedding column.
    const DEFAULT_VECTOR_COLUMN: Option<&'static str>;
}

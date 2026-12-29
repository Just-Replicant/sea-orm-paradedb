//! ParadeDB index DDL builders (`CREATE INDEX ... USING paradedb`, `DROP INDEX`,
//! `ALTER INDEX`, `REINDEX`, and `CREATE EXTENSION IF NOT EXISTS pg_search`).
//!
//! ```
//! use sea_query_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
//! use sea_query_paradedb::tokenizer::{SimpleOptions, Tokenizer};
//!
//! let sql = ParadeDbIndex::create("search_idx")
//!     .on("mock_items")
//!     .key("id")
//!     .field(
//!         ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
//!             SimpleOptions::default().stemmer("english"),
//!         )),
//!     )
//!     .build_sql()
//!     .unwrap();
//! assert!(sql.contains("USING paradedb"));
//! assert!(sql.contains("pdb.simple"));
//! ```

use sea_query::{
    Condition, DynIden, Expr, IntoCondition, IntoIden, IntoTableRef, PostgresQueryBuilder, Query,
    QuotedBuilder, TableRef, TableRefBuilder,
};

use crate::error::ValidationError;
use crate::tokenizer::{Tokenizer, format_f64, quote_sql_string, validate_alias, validate_ident};

/// PostgreSQL's maximum number of columns in a single index definition.
pub const MAX_INDEX_COLUMNS: usize = 32;

/// Session GUC required to partition a vector index by a scalar column.
pub const VECTOR_ALLOW_SCALAR_PARTITION_SQL: &str =
    "SET paradedb.vector_allow_scalar_partition = on";

/// Restores [`VECTOR_ALLOW_SCALAR_PARTITION_SQL`] after index DDL.
pub const VECTOR_RESET_SCALAR_PARTITION_SQL: &str = "RESET paradedb.vector_allow_scalar_partition";

/// Maximum vector dimensions supported by `pdb.vector(N)`.
pub const MAX_VECTOR_DIMENSIONS: u32 = 16_000;

/// Distance metric for a ParadeDB or pgvector indexed vector column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VectorMetric {
    /// Euclidean (L2) distance (`<->`).
    L2,
    /// Cosine distance (`<=>`).
    Cosine,
    /// Negative inner product (`<#>`).
    InnerProduct,
}

/// Operator class family for a vector column in a ParadeDB index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum VectorOpClass {
    /// Native ParadeDB vector operator classes (`pdb.vector_*_ops`).
    #[default]
    ParadeDb,
    /// pgvector operator classes (`vector_*_ops`).
    PgVector,
}

impl VectorMetric {
    /// Returns the PostgreSQL vector distance operator (`<->`, `<=>`, or `<#>`).
    #[must_use]
    pub const fn operator(self) -> &'static str {
        match self {
            Self::L2 => "<->",
            Self::Cosine => "<=>",
            Self::InnerProduct => "<#>",
        }
    }

    /// Returns the PostgreSQL operator class name for this metric and family.
    #[must_use]
    pub const fn opclass_name(self, family: VectorOpClass) -> &'static str {
        match (family, self) {
            (VectorOpClass::ParadeDb, Self::L2) => "pdb.vector_l2_ops",
            (VectorOpClass::ParadeDb, Self::Cosine) => "pdb.vector_cosine_ops",
            (VectorOpClass::ParadeDb, Self::InnerProduct) => "pdb.vector_ip_ops",
            (VectorOpClass::PgVector, Self::L2) => "vector_l2_ops",
            (VectorOpClass::PgVector, Self::Cosine) => "vector_cosine_ops",
            (VectorOpClass::PgVector, Self::InnerProduct) => "vector_ip_ops",
        }
    }
}

/// Formats and validates a `pdb.vector(N)` column type definition (`1..=16_000`).
pub fn pdb_vector_type(dimensions: u32) -> Result<String, ValidationError> {
    if dimensions == 0 || dimensions > MAX_VECTOR_DIMENSIONS {
        return Err(ValidationError::InvalidVectorDimensions(dimensions));
    }
    Ok(format!("pdb.vector({dimensions})"))
}

/// A vector column entry in a ParadeDB index (`embedding pdb.vector_cosine_ops`).
///
/// ParadeDB supports at most one vector column per index.
///
/// Use [`VectorField::col`] for native `pdb.vector(N)` columns and
/// [`VectorField::pgvector_col`] for existing pgvector `vector(N)` columns.
/// `pdb.vector_*_ops` and `vector_*_ops` are not interchangeable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VectorField {
    column: DynIden,
    metric: VectorMetric,
    opclass: VectorOpClass,
}

impl VectorField {
    /// Creates a vector field using ParadeDB's native `pdb.vector_*_ops` operator class.
    ///
    /// The column type must be `pdb.vector(N)`.
    #[must_use]
    pub fn col<C: IntoIden>(column: C, metric: VectorMetric) -> Self {
        Self {
            column: column.into_iden(),
            metric,
            opclass: VectorOpClass::ParadeDb,
        }
    }

    /// Creates a vector field using pgvector's `vector_*_ops` operator class.
    ///
    /// The column type must be pgvector `vector(N)`. ParadeDB rejects
    /// `vector_*_ops` on native `pdb.vector` columns.
    #[must_use]
    pub fn pgvector_col<C: IntoIden>(column: C, metric: VectorMetric) -> Self {
        Self {
            column: column.into_iden(),
            metric,
            opclass: VectorOpClass::PgVector,
        }
    }

    /// Switches this field to use pgvector's `vector_*_ops` operator class.
    #[must_use]
    pub fn pgvector(mut self) -> Self {
        self.opclass = VectorOpClass::PgVector;
        self
    }

    /// Explicitly selects the operator class family.
    #[must_use]
    pub fn opclass(mut self, opclass: VectorOpClass) -> Self {
        self.opclass = opclass;
        self
    }

    /// Returns the distance metric.
    #[must_use]
    pub const fn metric(&self) -> VectorMetric {
        self.metric
    }

    /// Returns the unquoted vector column name used for `partition_by` checks.
    #[must_use]
    pub fn column_name(&self) -> String {
        self.column.to_string()
    }

    /// Renders this vector field for `CREATE INDEX ... USING paradedb (...)`.
    pub(crate) fn to_sql(&self) -> String {
        let col = quote_iden(&self.column);
        let op = self.metric.opclass_name(self.opclass);
        format!("{col} {op}")
    }
}

/// Vector quantization configuration for `WITH (quantization = ...)`.
///
/// ParadeDB accepts either `0` (disabled, full-precision vectors only) or
/// 1 to 3 layers where each layer uses 1 to 4 bits per dimension (e.g. `'[1,1]'`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Quantization {
    /// Disable quantization (`quantization = 0`).
    Disabled,
    /// Quantization layer bit widths (1..=3 layers, each 1..=4 bits).
    Layers(Vec<u8>),
}

impl Quantization {
    /// Disables vector quantization (`quantization = 0`).
    #[must_use]
    pub const fn disabled() -> Self {
        Self::Disabled
    }

    /// Configures 1..=3 quantization layers with bit widths in `1..=4`.
    #[must_use]
    pub fn layers(bits: impl Into<Vec<u8>>) -> Self {
        Self::Layers(bits.into())
    }

    /// Validates this quantization configuration.
    pub fn validate(&self) -> Result<(), ValidationError> {
        match self {
            Self::Disabled => Ok(()),
            Self::Layers(layers) => {
                if layers.is_empty() || layers.len() > 3 {
                    return Err(ValidationError::InvalidQuantization {
                        reason: format!("expected 1 to 3 layers, got {}", layers.len()),
                    });
                }
                for (idx, &bits) in layers.iter().enumerate() {
                    if !(1..=4).contains(&bits) {
                        return Err(ValidationError::InvalidQuantization {
                            reason: format!(
                                "layer {idx} has bit width {bits}; each layer must be 1 to 4 bits"
                            ),
                        });
                    }
                }
                Ok(())
            }
        }
    }

    pub(crate) fn to_sql_literal(&self) -> Result<String, ValidationError> {
        self.validate()?;
        match self {
            Self::Disabled => Ok("0".to_string()),
            Self::Layers(layers) => {
                let inner = layers
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(",");
                Ok(format!("'[{inner}]'"))
            }
        }
    }
}

/// Source expression for a [`ParadeDbField`].
#[derive(Debug, Clone)]
enum FieldSource {
    /// Plain scalar, text, JSON document, or array column.
    Column(DynIden),
    /// JSON/JSONB sub-path extraction (`col->>'k'`, `col->'k'`, `col->'a'->>'b'`).
    JsonPath {
        column: DynIden,
        keys: Vec<String>,
        as_text: bool,
    },
    /// Arbitrary PostgreSQL expression (e.g. `lower("email")`, `"a" || ' ' || "b"`).
    Expr(Expr),
    /// Composite row wrapper for tables with more than 32 indexed columns:
    /// `ROW("c1", "c2", ...)::"composite_type"`.
    Composite {
        columns: Vec<DynIden>,
        type_name: DynIden,
    },
    /// Non-text expression indexed with `::pdb.alias('name')`.
    AliasExpr { expr: Expr, alias: String },
    /// Dynamic JSON rules cast (`col::pdb.json_dynamic(...)`, `pg_search` 0.28.4+).
    JsonDynamic {
        column: DynIden,
        rules: crate::json::JsonDynamicRules,
    },
}

/// A non-vector field entry in a ParadeDB index.
///
/// Supports plain columns, text arrays, JSON documents, JSON sub-paths,
/// SQL expressions, composite types for 32+ columns, and optional tokenizer casts.
#[derive(Debug, Clone)]
pub struct ParadeDbField {
    source: FieldSource,
    tokenizer: Option<Tokenizer>,
}

impl ParadeDbField {
    /// Indexes a plain column (scalar, text, JSON/JSONB document, or `text[]` array).
    #[must_use]
    pub fn col<C: IntoIden>(column: C) -> Self {
        Self {
            source: FieldSource::Column(column.into_iden()),
            tokenizer: None,
        }
    }

    /// Indexes a `text[]` / `varchar[]` array column.
    ///
    /// Semantically identical to [`ParadeDbField::col`] and provided for readability.
    #[must_use]
    pub fn array<C: IntoIden>(column: C) -> Self {
        Self::col(column)
    }

    /// Indexes a single JSON/JSONB text sub-path (`col->>'key'`).
    #[must_use]
    pub fn json_text<C: IntoIden>(column: C, key: impl Into<String>) -> Self {
        Self {
            source: FieldSource::JsonPath {
                column: column.into_iden(),
                keys: vec![key.into()],
                as_text: true,
            },
            tokenizer: None,
        }
    }

    /// Indexes a single JSON/JSONB object sub-path (`col->'key'`).
    #[must_use]
    pub fn json_field<C: IntoIden>(column: C, key: impl Into<String>) -> Self {
        Self {
            source: FieldSource::JsonPath {
                column: column.into_iden(),
                keys: vec![key.into()],
                as_text: false,
            },
            tokenizer: None,
        }
    }

    /// Indexes a nested JSON/JSONB text sub-path (`col->'a'->'b'->>'c'`).
    #[must_use]
    pub fn json_path_text<C, I, S>(column: C, path: I) -> Self
    where
        C: IntoIden,
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            source: FieldSource::JsonPath {
                column: column.into_iden(),
                keys: path.into_iter().map(Into::into).collect(),
                as_text: true,
            },
            tokenizer: None,
        }
    }

    /// Indexes an arbitrary SQL expression (e.g. `Expr::cust("lower(\"email\")")`).
    #[must_use]
    pub fn expr(expr: Expr) -> Self {
        Self {
            source: FieldSource::Expr(expr),
            tokenizer: None,
        }
    }

    /// Indexes a non-text SQL expression as `((expr)::pdb.alias('name'))`.
    #[must_use]
    pub fn expr_alias(expr: Expr, alias: impl Into<String>) -> Self {
        Self {
            source: FieldSource::AliasExpr {
                expr,
                alias: alias.into(),
            },
            tokenizer: None,
        }
    }

    /// Indexes multiple columns wrapped in a composite type (`ROW(c1, c2, ...)::type_name`)
    /// to work around PostgreSQL's 32-column index limit.
    #[must_use]
    pub fn composite<I, C, T>(columns: I, composite_type: T) -> Self
    where
        I: IntoIterator<Item = C>,
        C: IntoIden,
        T: IntoIden,
    {
        Self {
            source: FieldSource::Composite {
                columns: columns.into_iter().map(IntoIden::into_iden).collect(),
                type_name: composite_type.into_iden(),
            },
            tokenizer: None,
        }
    }

    /// Indexes a JSON/JSONB column with `pdb.json_dynamic(...)` rules (`pg_search` 0.28.4+).
    #[must_use]
    pub fn json_dynamic<C: IntoIden>(column: C, rules: crate::json::JsonDynamicRules) -> Self {
        Self {
            source: FieldSource::JsonDynamic {
                column: column.into_iden(),
                rules,
            },
            tokenizer: None,
        }
    }

    /// Indexes a scalar column as a literal text alias: `(col::pdb.literal('alias=<alias>'))`.
    ///
    /// Useful when indexing a numeric ID (e.g. `customer_id`) beside its scalar form so
    /// `pdb.agg` can bucket it as a terms facet.
    #[must_use]
    pub fn scalar_text_alias<C: IntoIden>(column: C, alias: impl Into<String>) -> Self {
        Self::col(column).with_tokenizer(Tokenizer::literal(
            crate::tokenizer::LiteralOptions::default().alias(alias),
        ))
    }

    /// Indexes `lower(col)` with the `literal` tokenizer for case-insensitive Top-K text sorts.
    #[must_use]
    pub fn lower_literal<C: IntoIden>(column: C) -> Self {
        let col_sql = quote_iden(&column.into_iden());
        Self::expr(Expr::cust(format!("lower({col_sql})"))).with_tokenizer(Tokenizer::literal(
            crate::tokenizer::LiteralOptions::default(),
        ))
    }

    /// Indexes `lower(col)` with the `literal` tokenizer and an explicit field alias.
    #[must_use]
    pub fn lower_literal_with_alias<C: IntoIden>(column: C, alias: impl Into<String>) -> Self {
        let col_sql = quote_iden(&column.into_iden());
        Self::expr(Expr::cust(format!("lower({col_sql})"))).with_tokenizer(Tokenizer::literal(
            crate::tokenizer::LiteralOptions::default().alias(alias),
        ))
    }

    /// Attaches a ParadeDB tokenizer cast to this field.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Tokenizer) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    pub(crate) fn to_sql(&self) -> Result<String, ValidationError> {
        match (&self.source, &self.tokenizer) {
            (FieldSource::Column(col), None) => Ok(quote_iden(col)),
            (FieldSource::Column(col), Some(tok)) => {
                let cast = tok.to_sql_cast()?;
                Ok(format!("({}::{cast})", quote_iden(col)))
            }
            (
                FieldSource::JsonPath {
                    column,
                    keys,
                    as_text,
                },
                tok_opt,
            ) => {
                if keys.is_empty() || keys.iter().any(String::is_empty) {
                    return Err(ValidationError::EmptyJsonPath);
                }
                let mut expr_sql = quote_iden(column);
                let last_idx = keys.len() - 1;
                for (i, key) in keys.iter().enumerate() {
                    let op = if *as_text && i == last_idx {
                        "->>"
                    } else {
                        "->"
                    };
                    expr_sql.push_str(op);
                    expr_sql.push_str(&quote_sql_string(key));
                }
                match tok_opt {
                    None => Ok(format!("({expr_sql})")),
                    Some(tok) => {
                        let cast = tok.to_sql_cast()?;
                        Ok(format!("(({expr_sql})::{cast})"))
                    }
                }
            }
            (FieldSource::Expr(expr), tok_opt) => {
                let rendered = render_expr_sql(expr)?;
                match tok_opt {
                    None => Ok(format!("({rendered})")),
                    Some(tok) => {
                        let cast = tok.to_sql_cast()?;
                        Ok(format!("(({rendered})::{cast})"))
                    }
                }
            }
            (FieldSource::JsonDynamic { column, rules }, _) => {
                let cast = rules.to_sql_cast()?;
                Ok(format!("({}::{cast})", quote_iden(column)))
            }
            (FieldSource::AliasExpr { expr, alias }, tok_opt) => {
                if tok_opt.is_some() {
                    return Err(ValidationError::InvalidExpression(
                        "pdb.alias fields do not accept a tokenizer cast".to_string(),
                    ));
                }
                validate_alias(alias)?;
                let rendered = render_expr_sql(expr)?;
                Ok(format!(
                    "(({rendered})::{}({}))",
                    crate::tokenizer::PDB_TYPE_TOKENIZER_ALIAS,
                    quote_sql_string(alias)
                ))
            }
            (FieldSource::Composite { columns, type_name }, tok_opt) => {
                if columns.is_empty() {
                    return Err(ValidationError::EmptyCompositeColumns);
                }
                let cols = columns
                    .iter()
                    .map(quote_iden)
                    .collect::<Vec<_>>()
                    .join(", ");
                let ty = quote_iden(type_name);
                let row_expr = format!("ROW({cols})::{ty}");
                match tok_opt {
                    None => Ok(format!("({row_expr})")),
                    Some(tok) => {
                        let cast = tok.to_sql_cast()?;
                        Ok(format!("(({row_expr})::{cast})"))
                    }
                }
            }
        }
    }
}

/// Per-index `WITH (...)` search and write storage parameters for a ParadeDB index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParadeDbIndexOptions {
    /// Segment partitioning column(s) (`partition_by = '...'`).
    /// Use `""` to disable automatic vector partitioning.
    pub partition_by: Option<String>,
    /// Target number of segments during `CREATE INDEX` / `REINDEX`.
    pub target_segment_count: Option<u32>,
    /// Default search-time tokenizer for text and JSON fields.
    pub search_tokenizer: Option<Tokenizer>,
    /// Fraction of vectors sampled for IVF training (`0.0..=1.0`; `0` = automatic).
    pub training_sample_ratio: Option<f64>,
    /// Target indexed vectors per IVF cluster (`>= 1`, default `400`).
    pub target_leaf_size: Option<u32>,
    /// Vector quantization layer widths (`0` or 1..=3 layers of 1..=4 bits).
    pub quantization: Option<Quantization>,
    /// Route queries through one-bit compressed centroids (`true` | `false`).
    pub vector_router_quantization: Option<bool>,
    /// Number of IVF clusters each vector is assigned to (`1` or `2`).
    pub replication: Option<u8>,
    /// Foreground merge thresholds (e.g. `"0"` or `"100KB, 1MB"`).
    pub layer_sizes: Option<String>,
    /// Write-triggered background merge thresholds (e.g. `"0"` or `"100KB, 1MB, 10MB"`).
    pub background_layer_sizes: Option<String>,
    /// Number of rows buffered in mutable segments.
    pub mutable_segment_rows: Option<u64>,
}

impl ParadeDbIndexOptions {
    /// Returns `true` if no `WITH (...)` option is set.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.partition_by.is_none()
            && self.target_segment_count.is_none()
            && self.search_tokenizer.is_none()
            && self.training_sample_ratio.is_none()
            && self.target_leaf_size.is_none()
            && self.quantization.is_none()
            && self.vector_router_quantization.is_none()
            && self.replication.is_none()
            && self.layer_sizes.is_none()
            && self.background_layer_sizes.is_none()
            && self.mutable_segment_rows.is_none()
    }

    /// Validates and renders the key=value entries for `WITH (...)` or `SET (...)`.
    pub fn render_entries(&self) -> Result<Vec<String>, ValidationError> {
        let mut entries = Vec::new();
        if let Some(ref partition_by) = self.partition_by {
            validate_partition_by(partition_by)?;
            entries.push(format!("partition_by = {}", quote_sql_string(partition_by)));
        }
        if let Some(count) = self.target_segment_count {
            if count == 0 {
                return Err(ValidationError::InvalidTargetSegmentCount(count));
            }
            entries.push(format!("target_segment_count = {count}"));
        }
        if let Some(ref tok) = self.search_tokenizer {
            let val = tok.to_search_tokenizer_value()?;
            entries.push(format!("search_tokenizer = {}", quote_sql_string(&val)));
        }
        if let Some(ratio) = self.training_sample_ratio {
            if !ratio.is_finite() || !(0.0..=1.0).contains(&ratio) {
                return Err(ValidationError::InvalidTrainingSampleRatio(ratio));
            }
            entries.push(format!("training_sample_ratio = {}", format_f64(ratio)));
        }
        if let Some(leaf) = self.target_leaf_size {
            if leaf == 0 {
                return Err(ValidationError::InvalidTargetLeafSize(leaf));
            }
            entries.push(format!("target_leaf_size = {leaf}"));
        }
        if let Some(ref quant) = self.quantization {
            let lit = quant.to_sql_literal()?;
            entries.push(format!("quantization = {lit}"));
        }
        if let Some(vrq) = self.vector_router_quantization {
            entries.push(format!("vector_router_quantization = {vrq}"));
        }
        if let Some(rep) = self.replication {
            if rep != 1 && rep != 2 {
                return Err(ValidationError::InvalidReplication(rep));
            }
            entries.push(format!("replication = {rep}"));
        }
        if let Some(ref ls) = self.layer_sizes {
            validate_layer_sizes("layer_sizes", ls)?;
            entries.push(format!("layer_sizes = {}", quote_sql_string(ls)));
        }
        if let Some(ref bls) = self.background_layer_sizes {
            validate_layer_sizes("background_layer_sizes", bls)?;
            entries.push(format!(
                "background_layer_sizes = {}",
                quote_sql_string(bls)
            ));
        }
        if let Some(rows) = self.mutable_segment_rows {
            if rows == 0 {
                return Err(ValidationError::InvalidMutableSegmentRows(rows));
            }
            entries.push(format!("mutable_segment_rows = {rows}"));
        }
        Ok(entries)
    }
}

/// Entrypoint for ParadeDB index and extension DDL statements.
#[derive(Debug, Clone, Copy)]
pub struct ParadeDbIndex;

impl ParadeDbIndex {
    /// Starts a `CREATE INDEX ... USING paradedb` statement.
    #[must_use]
    pub fn create(name: impl Into<String>) -> ParadeDbIndexCreateStatement {
        ParadeDbIndexCreateStatement::new(name)
    }

    /// Starts a `DROP INDEX` statement.
    #[must_use]
    pub fn drop(name: impl Into<String>) -> ParadeDbIndexDropStatement {
        ParadeDbIndexDropStatement::new(name)
    }

    /// Starts an `ALTER INDEX ... SET/RESET (...)` statement.
    #[must_use]
    pub fn alter(name: impl Into<String>) -> ParadeDbIndexAlterStatement {
        ParadeDbIndexAlterStatement::new(name)
    }

    /// Starts a `REINDEX INDEX` statement.
    #[must_use]
    pub fn reindex(name: impl Into<String>) -> ParadeDbReindexStatement {
        ParadeDbReindexStatement::new(name)
    }

    /// Starts a `CREATE EXTENSION IF NOT EXISTS pg_search` statement.
    #[must_use]
    pub fn create_extension() -> CreatePgSearchExtensionStatement {
        CreatePgSearchExtensionStatement::default()
    }
}

/// Builder for `CREATE INDEX [CONCURRENTLY] [IF NOT EXISTS] name ON table USING paradedb (...) [WITH (...)] [WHERE ...]`.
///
/// PostgreSQL creates the index in the same schema as the target table, so the
/// index name itself is unqualified. Qualify the table with `.on((schema, table))`
/// when needed.
///
/// ```
/// use sea_query_paradedb::indexing::{ParadeDbField, ParadeDbIndex};
/// use sea_query_paradedb::tokenizer::{LiteralOptions, SimpleOptions, Tokenizer};
///
/// let sql = ParadeDbIndex::create("search_idx")
///     .on("items")
///     .key("id")
///     .field(
///         ParadeDbField::col("description").with_tokenizer(Tokenizer::simple(
///             SimpleOptions::default().stemmer("english"),
///         )),
///     )
///     .field(
///         ParadeDbField::col("category")
///             .with_tokenizer(Tokenizer::literal(LiteralOptions::default())),
///     )
///     .build_sql()
///     .unwrap();
/// assert!(sql.contains("USING paradedb"));
/// ```
#[derive(Debug, Clone)]
pub struct ParadeDbIndexCreateStatement {
    name: String,
    table: Option<TableRef>,
    concurrently: bool,
    if_not_exists: bool,
    key: Option<DynIden>,
    fields: Vec<ParadeDbField>,
    vector_fields: Vec<VectorField>,
    options: ParadeDbIndexOptions,
    where_clause: Option<Condition>,
    allow_scalar_partition: bool,
}

impl ParadeDbIndexCreateStatement {
    /// Creates a new `CREATE INDEX ... USING paradedb` builder.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            table: None,
            concurrently: false,
            if_not_exists: false,
            key: None,
            fields: Vec::new(),
            vector_fields: Vec::new(),
            options: ParadeDbIndexOptions::default(),
            where_clause: None,
            allow_scalar_partition: false,
        }
    }

    /// Sets the target table (supports plain table or `(Schema, Table)`).
    #[must_use]
    pub fn on<T: IntoTableRef>(mut self, table: T) -> Self {
        self.table = Some(table.into_table_ref());
        self
    }

    /// Emits `IF NOT EXISTS`.
    #[must_use]
    pub fn if_not_exists(mut self) -> Self {
        self.if_not_exists = true;
        self
    }

    /// Emits `CONCURRENTLY`. Must run outside a transaction.
    #[must_use]
    pub fn concurrently(mut self) -> Self {
        self.concurrently = true;
        self
    }

    /// Sets the unique key column (typically the primary key) placed first in the index.
    #[must_use]
    pub fn key<C: IntoIden>(mut self, column: C) -> Self {
        self.key = Some(column.into_iden());
        self
    }

    /// Appends a [`ParadeDbField`] to the index definition.
    #[must_use]
    pub fn field(mut self, field: ParadeDbField) -> Self {
        self.fields.push(field);
        self
    }

    /// Appends multiple [`ParadeDbField`] entries to the index definition.
    #[must_use]
    pub fn fields<I>(mut self, fields: I) -> Self
    where
        I: IntoIterator<Item = ParadeDbField>,
    {
        self.fields.extend(fields);
        self
    }

    /// Adds a [`VectorField`] to the index.
    ///
    /// ParadeDB allows at most one vector column per index; adding more than one
    /// fails validation with [`ValidationError::MultipleVectorFields`].
    #[must_use]
    pub fn vector(mut self, vector: VectorField) -> Self {
        self.vector_fields.push(vector);
        self
    }

    /// Sets `WITH (partition_by = 'col1, col2')` from one or more columns.
    ///
    /// Pass an empty iterator or call [`Self::unpartitioned`] to emit
    /// `partition_by = ''` and disable automatic vector partitioning.
    #[must_use]
    pub fn partition_by<I, C>(mut self, columns: I) -> Self
    where
        I: IntoIterator<Item = C>,
        C: IntoIden,
    {
        self.options.partition_by = Some(join_partition_columns(columns));
        self
    }

    /// Sets `WITH (partition_by = '...')` from a preformatted column list.
    ///
    /// Prefer [`Self::partition_by`] for typed columns. Pass `""` to disable
    /// vector partitioning.
    #[must_use]
    pub fn partition_by_raw(mut self, partition_by: impl Into<String>) -> Self {
        self.options.partition_by = Some(partition_by.into());
        self
    }

    /// Disables automatic vector partitioning (`partition_by = ''`).
    #[must_use]
    pub fn unpartitioned(self) -> Self {
        self.partition_by_raw("")
    }

    /// Allows a vector index to `partition_by` a scalar column.
    ///
    /// Callers must also run [`VECTOR_ALLOW_SCALAR_PARTITION_SQL`] in the same
    /// session before `CREATE INDEX`. Migration helpers do this automatically.
    #[must_use]
    pub fn allow_scalar_partition(mut self) -> Self {
        self.allow_scalar_partition = true;
        self
    }

    /// Sets `WITH (target_segment_count = N)`.
    #[must_use]
    pub fn target_segment_count(mut self, count: u32) -> Self {
        self.options.target_segment_count = Some(count);
        self
    }

    /// Sets `WITH (search_tokenizer = '...')`.
    #[must_use]
    pub fn search_tokenizer(mut self, tokenizer: Tokenizer) -> Self {
        self.options.search_tokenizer = Some(tokenizer);
        self
    }

    /// Sets `WITH (training_sample_ratio = R)` (`0.0..=1.0`).
    #[must_use]
    pub fn training_sample_ratio(mut self, ratio: f64) -> Self {
        self.options.training_sample_ratio = Some(ratio);
        self
    }

    /// Sets `WITH (target_leaf_size = N)`.
    #[must_use]
    pub fn target_leaf_size(mut self, size: u32) -> Self {
        self.options.target_leaf_size = Some(size);
        self
    }

    /// Sets `WITH (quantization = ...)`.
    #[must_use]
    pub fn quantization(mut self, quantization: Quantization) -> Self {
        self.options.quantization = Some(quantization);
        self
    }

    /// Sets `WITH (vector_router_quantization = true|false)`.
    #[must_use]
    pub fn vector_router_quantization(mut self, enabled: bool) -> Self {
        self.options.vector_router_quantization = Some(enabled);
        self
    }

    /// Sets `WITH (replication = 1|2)`.
    #[must_use]
    pub fn replication(mut self, replication: u8) -> Self {
        self.options.replication = Some(replication);
        self
    }

    /// Sets `WITH (layer_sizes = '...')`.
    #[must_use]
    pub fn layer_sizes(mut self, sizes: impl Into<String>) -> Self {
        self.options.layer_sizes = Some(sizes.into());
        self
    }

    /// Sets `WITH (background_layer_sizes = '...')`.
    #[must_use]
    pub fn background_layer_sizes(mut self, sizes: impl Into<String>) -> Self {
        self.options.background_layer_sizes = Some(sizes.into());
        self
    }

    /// Sets `WITH (mutable_segment_rows = N)`.
    #[must_use]
    pub fn mutable_segment_rows(mut self, rows: u64) -> Self {
        self.options.mutable_segment_rows = Some(rows);
        self
    }

    /// Adds a partial-index `WHERE` predicate (AND-ed with any previous predicate).
    #[must_use]
    pub fn and_where<C: IntoCondition>(mut self, condition: C) -> Self {
        let cond = match self.where_clause.take() {
            Some(existing) => Condition::all().add(existing).add(condition),
            None => Condition::all().add(condition),
        };
        self.where_clause = Some(cond);
        self
    }

    /// Replaces the partial-index `WHERE` condition.
    #[must_use]
    pub fn cond_where(mut self, condition: Condition) -> Self {
        self.where_clause = Some(condition);
        self
    }

    /// Returns the partial-index `WHERE` predicate so query helpers (e.g. `.pdb_partial(...)`)
    /// can AND it automatically and guarantee partial-index eligibility.
    #[must_use]
    pub fn partial_predicate(&self) -> Option<PartialIndexPredicate> {
        self.where_clause.clone().map(PartialIndexPredicate::new)
    }

    /// Exposes the partial-index `WHERE` condition so query builders can repeat
    /// the exact predicate required for ParadeDB to choose the partial index.
    #[must_use]
    pub fn where_condition(&self) -> Option<&Condition> {
        self.where_clause.as_ref()
    }

    /// Returns whether `CONCURRENTLY` is enabled on this statement.
    #[must_use]
    pub const fn is_concurrent(&self) -> bool {
        self.concurrently
    }

    /// Returns whether this statement needs `SET paradedb.vector_allow_scalar_partition = on`.
    #[must_use]
    pub fn requires_vector_scalar_partition_guc(&self) -> bool {
        self.allow_scalar_partition
            && !self.vector_fields.is_empty()
            && self
                .options
                .partition_by
                .as_deref()
                .is_some_and(|partition_by| {
                    !partition_by.is_empty()
                        && self
                            .vector_fields
                            .first()
                            .is_none_or(|vector| partition_by != vector.column_name())
                })
    }

    /// Validates all fields, tokenizers, and options and renders PostgreSQL DDL.
    pub fn build_sql(&self) -> Result<String, ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::MissingIndexName);
        }
        let table = self.table.as_ref().ok_or(ValidationError::MissingTable)?;
        if self.vector_fields.len() > 1 {
            return Err(ValidationError::MultipleVectorFields);
        }

        let mut field_sqls = Vec::new();
        if let Some(ref key) = self.key {
            field_sqls.push(quote_iden(key));
        }
        for field in &self.fields {
            field_sqls.push(field.to_sql()?);
        }
        for vec_field in &self.vector_fields {
            field_sqls.push(vec_field.to_sql());
        }
        if field_sqls.is_empty() {
            return Err(ValidationError::EmptyIndexFields);
        }
        if field_sqls.len() > MAX_INDEX_COLUMNS {
            return Err(ValidationError::TooManyIndexColumns(field_sqls.len()));
        }
        self.validate_vector_partition()?;

        let with_entries = self.options.render_entries()?;

        let mut sql = String::from("CREATE INDEX ");
        if self.concurrently {
            sql.push_str("CONCURRENTLY ");
        }
        if self.if_not_exists {
            sql.push_str("IF NOT EXISTS ");
        }
        sql.push_str(&quote_str_ident(&self.name));
        sql.push_str(" ON ");
        sql.push_str(&render_table_ref(table));
        sql.push_str(" USING paradedb (");
        sql.push_str(&field_sqls.join(", "));
        sql.push(')');

        if !with_entries.is_empty() {
            sql.push_str(" WITH (");
            sql.push_str(&with_entries.join(", "));
            sql.push(')');
        }

        if let Some(ref cond) = self.where_clause {
            let where_sql = render_where_condition(cond)?;
            sql.push_str(" WHERE ");
            sql.push_str(&where_sql);
        }

        Ok(sql)
    }

    fn validate_vector_partition(&self) -> Result<(), ValidationError> {
        let Some(vector) = self.vector_fields.first() else {
            return Ok(());
        };
        let Some(partition_by) = self.options.partition_by.as_deref() else {
            return Ok(());
        };
        if partition_by.is_empty() || partition_by == vector.column_name() {
            return Ok(());
        }
        if self.allow_scalar_partition {
            Ok(())
        } else {
            Err(ValidationError::VectorScalarPartitionRequiresGuc)
        }
    }
}

/// Builder for `DROP INDEX [CONCURRENTLY] [IF EXISTS] [schema.]name [CASCADE | RESTRICT]`.
#[derive(Debug, Clone)]
pub struct ParadeDbIndexDropStatement {
    name: String,
    schema: Option<DynIden>,
    concurrently: bool,
    if_exists: bool,
    cascade: Option<bool>,
}

impl ParadeDbIndexDropStatement {
    /// Creates a new `DROP INDEX` builder.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            schema: None,
            concurrently: false,
            if_exists: false,
            cascade: None,
        }
    }

    /// Qualifies the index with a schema name.
    #[must_use]
    pub fn schema<S: IntoIden>(mut self, schema: S) -> Self {
        self.schema = Some(schema.into_iden());
        self
    }

    /// Emits `CONCURRENTLY`. Must run outside a transaction.
    #[must_use]
    pub fn concurrently(mut self) -> Self {
        self.concurrently = true;
        self
    }

    /// Emits `IF EXISTS`.
    #[must_use]
    pub fn if_exists(mut self) -> Self {
        self.if_exists = true;
        self
    }

    /// Emits `CASCADE`.
    #[must_use]
    pub fn cascade(mut self) -> Self {
        self.cascade = Some(true);
        self
    }

    /// Emits `RESTRICT`.
    #[must_use]
    pub fn restrict(mut self) -> Self {
        self.cascade = Some(false);
        self
    }

    /// Returns whether `CONCURRENTLY` is enabled on this statement.
    #[must_use]
    pub const fn is_concurrent(&self) -> bool {
        self.concurrently
    }

    /// Validates and renders PostgreSQL `DROP INDEX` DDL.
    pub fn build_sql(&self) -> Result<String, ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::MissingIndexName);
        }
        let mut sql = String::from("DROP INDEX ");
        if self.concurrently {
            sql.push_str("CONCURRENTLY ");
        }
        if self.if_exists {
            sql.push_str("IF EXISTS ");
        }
        sql.push_str(&render_qualified_name(self.schema.as_ref(), &self.name));
        match self.cascade {
            Some(true) => sql.push_str(" CASCADE"),
            Some(false) => sql.push_str(" RESTRICT"),
            None => {}
        }
        Ok(sql)
    }
}

/// Allowlist of ParadeDB index storage parameters valid in `ALTER INDEX ... RESET (...)`.
const RESETTABLE_OPTIONS: &[&str] = &[
    "partition_by",
    "target_segment_count",
    "search_tokenizer",
    "training_sample_ratio",
    "target_leaf_size",
    "quantization",
    "vector_router_quantization",
    "replication",
    "layer_sizes",
    "background_layer_sizes",
    "mutable_segment_rows",
];

/// Builder for `ALTER INDEX [IF EXISTS] [schema.]name SET (...) | RESET (...)`.
#[derive(Debug, Clone)]
pub struct ParadeDbIndexAlterStatement {
    name: String,
    schema: Option<DynIden>,
    if_exists: bool,
    options: ParadeDbIndexOptions,
    reset_options: Vec<String>,
}

impl ParadeDbIndexAlterStatement {
    /// Creates a new `ALTER INDEX` builder.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            schema: None,
            if_exists: false,
            options: ParadeDbIndexOptions::default(),
            reset_options: Vec::new(),
        }
    }

    /// Qualifies the index with a schema name.
    #[must_use]
    pub fn schema<S: IntoIden>(mut self, schema: S) -> Self {
        self.schema = Some(schema.into_iden());
        self
    }

    /// Emits `IF EXISTS`.
    #[must_use]
    pub fn if_exists(mut self) -> Self {
        self.if_exists = true;
        self
    }

    /// Sets `partition_by` from one or more columns.
    #[must_use]
    pub fn partition_by<I, C>(mut self, columns: I) -> Self
    where
        I: IntoIterator<Item = C>,
        C: IntoIden,
    {
        self.options.partition_by = Some(join_partition_columns(columns));
        self
    }

    /// Sets `partition_by` from a preformatted column list.
    #[must_use]
    pub fn partition_by_raw(mut self, partition_by: impl Into<String>) -> Self {
        self.options.partition_by = Some(partition_by.into());
        self
    }

    /// Disables automatic vector partitioning (`partition_by = ''`).
    #[must_use]
    pub fn unpartitioned(self) -> Self {
        self.partition_by_raw("")
    }

    /// Sets `target_segment_count`.
    #[must_use]
    pub fn target_segment_count(mut self, count: u32) -> Self {
        self.options.target_segment_count = Some(count);
        self
    }

    /// Sets `search_tokenizer`.
    #[must_use]
    pub fn search_tokenizer(mut self, tokenizer: Tokenizer) -> Self {
        self.options.search_tokenizer = Some(tokenizer);
        self
    }

    /// Sets `training_sample_ratio`.
    #[must_use]
    pub fn training_sample_ratio(mut self, ratio: f64) -> Self {
        self.options.training_sample_ratio = Some(ratio);
        self
    }

    /// Sets `target_leaf_size`.
    #[must_use]
    pub fn target_leaf_size(mut self, size: u32) -> Self {
        self.options.target_leaf_size = Some(size);
        self
    }

    /// Sets `quantization`.
    #[must_use]
    pub fn quantization(mut self, quantization: Quantization) -> Self {
        self.options.quantization = Some(quantization);
        self
    }

    /// Sets `vector_router_quantization`.
    #[must_use]
    pub fn vector_router_quantization(mut self, enabled: bool) -> Self {
        self.options.vector_router_quantization = Some(enabled);
        self
    }

    /// Sets `replication`.
    #[must_use]
    pub fn replication(mut self, replication: u8) -> Self {
        self.options.replication = Some(replication);
        self
    }

    /// Sets `layer_sizes`.
    #[must_use]
    pub fn layer_sizes(mut self, sizes: impl Into<String>) -> Self {
        self.options.layer_sizes = Some(sizes.into());
        self
    }

    /// Sets `background_layer_sizes`.
    #[must_use]
    pub fn background_layer_sizes(mut self, sizes: impl Into<String>) -> Self {
        self.options.background_layer_sizes = Some(sizes.into());
        self
    }

    /// Sets `mutable_segment_rows`.
    #[must_use]
    pub fn mutable_segment_rows(mut self, rows: u64) -> Self {
        self.options.mutable_segment_rows = Some(rows);
        self
    }

    /// Adds a storage parameter to `RESET (...)`.
    ///
    /// Note: PostgreSQL `ALTER INDEX` executes either `SET (...)` or `RESET (...)`
    /// per statement; if both are populated, `build_sql` returns a validation error.
    #[must_use]
    pub fn reset(mut self, option: impl Into<String>) -> Self {
        self.reset_options.push(option.into());
        self
    }

    /// Validates and renders PostgreSQL `ALTER INDEX` DDL.
    pub fn build_sql(&self) -> Result<String, ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::MissingIndexName);
        }
        let set_entries = self.options.render_entries()?;
        if set_entries.is_empty() && self.reset_options.is_empty() {
            return Err(ValidationError::EmptyAlterOptions);
        }
        if !set_entries.is_empty() && !self.reset_options.is_empty() {
            return Err(ValidationError::InvalidOptionValue {
                option: "alter_index",
                value: "SET + RESET".to_string(),
                reason: "PostgreSQL ALTER INDEX accepts either SET (...) or RESET (...) per statement",
            });
        }
        for opt in &self.reset_options {
            if !RESETTABLE_OPTIONS.contains(&opt.as_str()) {
                return Err(ValidationError::InvalidOptionValue {
                    option: "reset",
                    value: opt.clone(),
                    reason: "unrecognized ParadeDB index storage parameter",
                });
            }
        }

        let mut sql = String::from("ALTER INDEX ");
        if self.if_exists {
            sql.push_str("IF EXISTS ");
        }
        sql.push_str(&render_qualified_name(self.schema.as_ref(), &self.name));
        if !set_entries.is_empty() {
            sql.push_str(" SET (");
            sql.push_str(&set_entries.join(", "));
            sql.push(')');
        } else {
            sql.push_str(" RESET (");
            sql.push_str(&self.reset_options.join(", "));
            sql.push(')');
        }
        Ok(sql)
    }
}

/// Builder for `REINDEX INDEX [CONCURRENTLY] [schema.]name`.
#[derive(Debug, Clone)]
pub struct ParadeDbReindexStatement {
    name: String,
    schema: Option<DynIden>,
    concurrently: bool,
}

impl ParadeDbReindexStatement {
    /// Creates a new `REINDEX INDEX` builder.
    #[must_use]
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            schema: None,
            concurrently: false,
        }
    }

    /// Qualifies the index with a schema name.
    #[must_use]
    pub fn schema<S: IntoIden>(mut self, schema: S) -> Self {
        self.schema = Some(schema.into_iden());
        self
    }

    /// Emits `CONCURRENTLY`. Must run outside a transaction.
    #[must_use]
    pub fn concurrently(mut self) -> Self {
        self.concurrently = true;
        self
    }

    /// Returns whether `CONCURRENTLY` is enabled on this statement.
    #[must_use]
    pub const fn is_concurrent(&self) -> bool {
        self.concurrently
    }

    /// Validates and renders PostgreSQL `REINDEX INDEX` DDL.
    pub fn build_sql(&self) -> Result<String, ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::MissingIndexName);
        }
        let mut sql = String::from("REINDEX INDEX ");
        if self.concurrently {
            sql.push_str("CONCURRENTLY ");
        }
        sql.push_str(&render_qualified_name(self.schema.as_ref(), &self.name));
        Ok(sql)
    }
}

/// Builder for `CREATE EXTENSION [IF NOT EXISTS] pg_search [WITH SCHEMA ...]`.
#[derive(Debug, Clone)]
pub struct CreatePgSearchExtensionStatement {
    if_not_exists: bool,
    schema: Option<DynIden>,
}

impl Default for CreatePgSearchExtensionStatement {
    fn default() -> Self {
        Self {
            if_not_exists: true,
            schema: None,
        }
    }
}

impl CreatePgSearchExtensionStatement {
    /// Controls whether `IF NOT EXISTS` is emitted (enabled by default).
    #[must_use]
    pub fn if_not_exists(mut self, enabled: bool) -> Self {
        self.if_not_exists = enabled;
        self
    }

    /// Optionally installs the extension into a specific schema (`WITH SCHEMA "schema"`).
    #[must_use]
    pub fn schema<S: IntoIden>(mut self, schema: S) -> Self {
        self.schema = Some(schema.into_iden());
        self
    }

    /// Renders the `CREATE EXTENSION` SQL statement.
    #[must_use]
    pub fn build_sql(&self) -> String {
        let mut sql = String::from("CREATE EXTENSION ");
        if self.if_not_exists {
            sql.push_str("IF NOT EXISTS ");
        }
        sql.push_str("pg_search");
        if let Some(ref schema) = self.schema {
            sql.push_str(" WITH SCHEMA ");
            sql.push_str(&quote_iden(schema));
        }
        sql
    }
}

pub(crate) fn quote_iden(iden: &DynIden) -> String {
    let mut s = String::new();
    PostgresQueryBuilder.prepare_iden(iden, &mut s);
    s
}

pub(crate) fn quote_str_ident(name: &str) -> String {
    let q = PostgresQueryBuilder.quote();
    let escaped = name.replace(q.right(), &format!("{}{}", q.right(), q.right()));
    format!("{}{}{}", q.left(), escaped, q.right())
}

pub(crate) fn render_table_ref(table_ref: &TableRef) -> String {
    let mut s = String::new();
    PostgresQueryBuilder.prepare_table_ref_iden(table_ref, &mut s);
    s
}

fn render_qualified_name(schema: Option<&DynIden>, name: &str) -> String {
    match schema {
        Some(s) => format!("{}.{}", quote_iden(s), quote_str_ident(name)),
        None => quote_str_ident(name),
    }
}

fn render_expr_sql(expr: &Expr) -> Result<String, ValidationError> {
    let sql = Query::select()
        .expr(expr.clone())
        .to_string(PostgresQueryBuilder);
    sql.strip_prefix("SELECT ")
        .map(str::to_string)
        .ok_or(ValidationError::InvalidExpression(sql))
}

fn render_where_condition(cond: &Condition) -> Result<String, ValidationError> {
    let sql = Query::select()
        .cond_where(cond.clone())
        .to_string(PostgresQueryBuilder);
    sql.split_once(" WHERE ")
        .map(|(_, where_sql)| where_sql.trim().to_string())
        .filter(|where_sql| !where_sql.is_empty())
        .ok_or(ValidationError::InvalidWhereClause(sql))
}

fn join_partition_columns<I, C>(columns: I) -> String
where
    I: IntoIterator<Item = C>,
    C: IntoIden,
{
    columns
        .into_iter()
        .map(|column| column.into_iden().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn validate_layer_sizes(option: &'static str, value: &str) -> Result<(), ValidationError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::InvalidOptionValue {
            option,
            value: value.to_string(),
            reason: "must not be empty; use '0' to disable merging",
        });
    }
    if trimmed == "0" {
        return Ok(());
    }
    for part in trimmed.split(',') {
        if !is_layer_size_token(part.trim()) {
            return Err(ValidationError::InvalidOptionValue {
                option,
                value: value.to_string(),
                reason: "must be '0' or a comma-separated list of sizes such as '100KB, 1MB'",
            });
        }
    }
    Ok(())
}

fn is_layer_size_token(token: &str) -> bool {
    let digit_count = token.chars().take_while(|c| c.is_ascii_digit()).count();
    if digit_count == 0 {
        return false;
    }
    matches!(
        token[digit_count..].to_ascii_uppercase().as_str(),
        "" | "KB" | "MB" | "GB" | "TB"
    )
}

fn validate_partition_by(partition_by: &str) -> Result<(), ValidationError> {
    if partition_by.is_empty() {
        return Ok(());
    }
    for part in partition_by.split(',') {
        let name = part.trim();
        if name.is_empty() {
            return Err(ValidationError::InvalidOptionValue {
                option: "partition_by",
                value: partition_by.to_string(),
                reason: "comma-separated column names must not contain empty entries",
            });
        }
        validate_ident(name).map_err(|_| ValidationError::InvalidOptionValue {
            option: "partition_by",
            value: name.to_string(),
            reason: "each partition column must be a PostgreSQL identifier",
        })?;
    }
    Ok(())
}

/// Reusable partial-index `WHERE` predicate returned by
/// [`ParadeDbIndexCreateStatement::partial_predicate`].
///
/// Pass to query helpers (such as SeaORM's `.pdb_partial(&pred)`) so the query
/// automatically includes the exact partial-index `WHERE` condition.
#[derive(Debug, Clone)]
pub struct PartialIndexPredicate {
    condition: Condition,
}

impl PartialIndexPredicate {
    /// Wraps a SeaQuery [`Condition`] as a reusable partial-index predicate.
    #[must_use]
    pub fn new(condition: Condition) -> Self {
        Self { condition }
    }

    /// Returns a cloned [`Condition`] for attaching to a query.
    #[must_use]
    pub fn condition(&self) -> Condition {
        self.condition.clone()
    }

    /// Consumes this predicate and returns the underlying [`Condition`].
    #[must_use]
    pub fn into_condition(self) -> Condition {
        self.condition
    }
}

/// Formats a `halfvec(N)` SQL column type with dimension validation.
pub fn pdb_halfvec_type(dimensions: u32) -> Result<String, ValidationError> {
    validate_vector_dims(dimensions)?;
    Ok(format!("halfvec({dimensions})"))
}

/// Formats a `sparsevec(N)` SQL column type with dimension validation.
pub fn pdb_sparsevec_type(dimensions: u32) -> Result<String, ValidationError> {
    validate_vector_dims(dimensions)?;
    Ok(format!("sparsevec({dimensions})"))
}

/// Formats a `bit(N)` SQL column type with dimension validation.
pub fn pdb_bit_type(dimensions: u32) -> Result<String, ValidationError> {
    validate_vector_dims(dimensions)?;
    Ok(format!("bit({dimensions})"))
}

fn validate_vector_dims(dimensions: u32) -> Result<(), ValidationError> {
    if dimensions == 0 || dimensions > MAX_VECTOR_DIMENSIONS {
        return Err(ValidationError::InvalidVectorDimensions(dimensions));
    }
    Ok(())
}

/// Generates `CREATE TYPE "<type_name>" AS ("col1" type1, "col2" type2, ...)`
/// for wrapping 32+ columns into a composite type indexed via [`ParadeDbField::composite`].
pub fn create_composite_type(
    type_name: &str,
    fields: &[(&str, &str)],
) -> Result<String, ValidationError> {
    if type_name.trim().is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "composite type name cannot be empty".to_string(),
        ));
    }
    if fields.is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "composite type requires at least one field".to_string(),
        ));
    }
    let mut cols = Vec::with_capacity(fields.len());
    for (name, sql_type) in fields {
        if name.trim().is_empty() || sql_type.trim().is_empty() {
            return Err(ValidationError::InvalidIdentifier(
                "composite type field name and SQL type must be non-empty".to_string(),
            ));
        }
        let q_name = format!("\"{}\"", name.replace('"', "\"\""));
        cols.push(format!("{q_name} {}", sql_type.trim()));
    }
    let q_type = format!("\"{}\"", type_name.replace('"', "\"\""));
    Ok(format!("CREATE TYPE {q_type} AS ({})", cols.join(", ")))
}

/// Renders `ALTER EXTENSION pg_search UPDATE` (or `UPDATE TO '<version>'`).
pub fn alter_extension_update_sql(target_version: Option<&str>) -> Result<String, ValidationError> {
    match target_version {
        None => Ok("ALTER EXTENSION pg_search UPDATE".to_string()),
        Some(v) => {
            if v.trim().is_empty() {
                return Err(ValidationError::InvalidIdentifier(
                    "target extension version cannot be empty".to_string(),
                ));
            }
            Ok(format!(
                "ALTER EXTENSION pg_search UPDATE TO {}",
                quote_sql_string(v.trim())
            ))
        }
    }
}

/// Generates the ordered DDL statements to convert an existing pgvector `vector(N)`
/// column to ParadeDB's native `pdb.vector(N)`:
///
/// 1. `DROP INDEX IF EXISTS "<old_index>"`
/// 2. `ALTER TABLE "<table>" ALTER COLUMN "<col>" TYPE pdb.vector(N) USING "<col>"::text::pdb.vector(N)`
/// 3. Recreated `CREATE INDEX ... USING paradedb (... <col> pdb.vector_*_ops)`
pub fn pgvector_to_pdb_vector_migration_sql(
    table: &str,
    column: &str,
    old_index_name: &str,
    dimensions: u32,
    recreate_index: &ParadeDbIndexCreateStatement,
) -> Result<Vec<String>, ValidationError> {
    let col_type = pdb_vector_type(dimensions)?;
    if table.trim().is_empty() || column.trim().is_empty() || old_index_name.trim().is_empty() {
        return Err(ValidationError::InvalidIdentifier(
            "table, column, and old_index_name must be non-empty".to_string(),
        ));
    }
    let q_tbl = format!("\"{}\"", table.replace('"', "\"\""));
    let q_col = format!("\"{}\"", column.replace('"', "\"\""));
    let q_idx = format!("\"{}\"", old_index_name.replace('"', "\"\""));
    let drop_sql = format!("DROP INDEX IF EXISTS {q_idx}");
    let alter_sql = format!(
        "ALTER TABLE {q_tbl} ALTER COLUMN {q_col} TYPE {col_type} USING {q_col}::text::{col_type}"
    );
    let create_sql = recreate_index.build_sql()?;
    Ok(vec![drop_sql, alter_sql, create_sql])
}

/// Helper that emits a materialized view + its ParadeDB index DDL for query shapes
/// outside join pushdown.
#[derive(Debug, Clone)]
pub struct MaterializedViewIndexHelper {
    view_name: String,
    select_sql: String,
    index_stmt: ParadeDbIndexCreateStatement,
}

impl MaterializedViewIndexHelper {
    /// Creates a new materialized-view + ParadeDB index helper.
    #[must_use]
    pub fn new(
        view_name: impl Into<String>,
        select_sql: impl Into<String>,
        index_stmt: ParadeDbIndexCreateStatement,
    ) -> Self {
        Self {
            view_name: view_name.into(),
            select_sql: select_sql.into(),
            index_stmt,
        }
    }

    /// Builds `[CREATE MATERIALIZED VIEW ..., CREATE INDEX ... USING paradedb ...]`.
    pub fn build_sql(&self) -> Result<Vec<String>, ValidationError> {
        if self.view_name.trim().is_empty() || self.select_sql.trim().is_empty() {
            return Err(ValidationError::InvalidIdentifier(
                "view_name and select_sql must be non-empty".to_string(),
            ));
        }
        let q_view = format!("\"{}\"", self.view_name.replace('"', "\"\""));
        let mv_sql = format!(
            "CREATE MATERIALIZED VIEW {q_view} AS {}",
            self.select_sql.trim()
        );
        let idx_sql = self.index_stmt.build_sql()?;
        Ok(vec![mv_sql, idx_sql])
    }

    /// Builds `REFRESH MATERIALIZED VIEW [CONCURRENTLY] "<view>"`.
    pub fn refresh_sql(&self, concurrently: bool) -> Result<String, ValidationError> {
        if self.view_name.trim().is_empty() {
            return Err(ValidationError::InvalidIdentifier(
                "view_name must be non-empty".to_string(),
            ));
        }
        let q_view = format!("\"{}\"", self.view_name.replace('"', "\"\""));
        if concurrently {
            Ok(format!("REFRESH MATERIALIZED VIEW CONCURRENTLY {q_view}"))
        } else {
            Ok(format!("REFRESH MATERIALIZED VIEW {q_view}"))
        }
    }
}

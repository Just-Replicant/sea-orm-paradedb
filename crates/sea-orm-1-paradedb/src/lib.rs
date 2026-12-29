//! ParadeDB (`pg_search` 0.28.4+) integration for **SeaORM 1.1** and **SeaQuery 0.32**.
//!
//! Shares tokenizers, `pdb.json_dynamic`, GUCs, Citus, logical replication, V1 SQL
//! rewrites, and version/validation logic with [`sea_query_paradedb`] (via its
//! `sea-query-0-32` feature), and renders `sea_query` 0.32 [`SimpleExpr`]
//! predicates for SeaORM 1.1 queries.
//!
//! ```
//! use sea_orm_1_paradedb::expr::ParadeDbExpr;
//! use sea_orm_1_paradedb::search::{self, ScoreVisibility};
//! use sea_query::{Alias, Expr, Order, PostgresQueryBuilder, Query};
//!
//! let score = search::score_with_visibility("id", ScoreVisibility::PrivateIndex).unwrap();
//! let (sql, _) = Query::select()
//!     .column(Alias::new("id"))
//!     .expr_as(score.clone(), Alias::new("score"))
//!     .from(Alias::new("mock_items"))
//!     .and_where(Expr::col(Alias::new("description")).pdb_match_any("running shoes"))
//!     .order_by_expr(score, Order::Desc)
//!     .limit(10)
//!     .build(PostgresQueryBuilder);
//! assert!(sql.contains("|||"));
//! assert!(sql.contains("pdb.score"));
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub use sea_query_paradedb::{
    CITUS_SHARED_PRELOAD_LIBRARIES, MIN_PG_SEARCH_VERSION, PDB_TYPE_JSON_DYNAMIC,
    SCHEMA_CHANGE_CHECKLIST, TARGET_PG_SEARCH_VERSION, ValidationError, citus, error, guc, json,
    migrate_v1, replication, rewrite_v1_sql, tokenizer, version,
};

use sea_orm::{ColumnTrait, DbErr, EntityTrait, QuerySelect, Select};
use sea_query::{Expr, IntoColumnRef, SimpleExpr, Value};
use thiserror::Error;

/// Unified error type for `sea-orm-1-paradedb`.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ParadeDbError {
    /// Validation error from a ParadeDB query, tokenizer, or DDL builder.
    #[error(transparent)]
    Validation(#[from] ValidationError),
    /// Underlying SeaORM 1.1 database error.
    #[error(transparent)]
    Database(#[from] DbErr),
}

/// SeaQuery 0.32 [`SimpleExpr`] operators (`@@@`, `|||`, `&&&`, `===`, `###`, `<->`, `<=>`, `<#>`).
pub mod expr {
    use super::*;

    fn binary(lhs: SimpleExpr, op: &str, rhs: SimpleExpr) -> SimpleExpr {
        SimpleExpr::Custom(format!(
            "({} {op} {})",
            render_simple_expr(lhs),
            render_simple_expr(rhs)
        ))
    }

    pub(crate) fn render_simple_expr(expr: SimpleExpr) -> String {
        let (sql, _) = sea_query::Query::select()
            .expr(expr)
            .build(sea_query::PostgresQueryBuilder);
        sql.strip_prefix("SELECT ").unwrap_or(&sql).to_string()
    }

    /// Formats a validated vector literal `[0.1,0.2,...]`.
    pub fn format_vector(values: &[f32]) -> Result<String, ValidationError> {
        if values.is_empty() || values.len() > 16_000 {
            return Err(ValidationError::InvalidVectorDimensions(
                u32::try_from(values.len()).unwrap_or(u32::MAX),
            ));
        }
        let mut out = String::from("[");
        for (i, &v) in values.iter().enumerate() {
            if !v.is_finite() {
                return Err(ValidationError::InvalidVectorOrder(format!(
                    "non-finite vector component: {v}"
                )));
            }
            if i > 0 {
                out.push(',');
            }
            out.push_str(&v.to_string());
        }
        out.push(']');
        Ok(out)
    }

    /// Extension trait adding ParadeDB operators to SeaQuery 0.32 `Expr` and `SimpleExpr`.
    pub trait ParadeDbExpr: Into<SimpleExpr> + Sized {
        /// General ParadeDB search operator (`@@@`).
        fn pdb_search(self, query: SimpleExpr) -> SimpleExpr {
            Expr::cust_with_exprs("$1 @@@ $2", [self.into(), query])
        }
        /// Match disjunction operator (`|||`).
        fn pdb_match_any(self, query: impl Into<String>) -> SimpleExpr {
            Expr::cust_with_exprs("$1 ||| $2", [self.into(), Expr::val(query.into()).into()])
        }
        /// Match conjunction operator (`&&&`).
        fn pdb_match_all(self, query: impl Into<String>) -> SimpleExpr {
            Expr::cust_with_exprs("$1 &&& $2", [self.into(), Expr::val(query.into()).into()])
        }
        /// Exact finalized-token term operator (`===`).
        fn pdb_term(self, token: impl Into<String>) -> SimpleExpr {
            Expr::cust_with_exprs("$1 === $2", [self.into(), Expr::val(token.into()).into()])
        }
        /// Phrase operator (`###`).
        fn pdb_phrase(self, phrase: impl Into<String>) -> SimpleExpr {
            Expr::cust_with_exprs("$1 ### $2", [self.into(), Expr::val(phrase.into()).into()])
        }
        /// Cosine vector distance (`<=> $1::pdb.vector`).
        fn try_cosine_distance(self, query_vec: &[f32]) -> Result<SimpleExpr, ValidationError> {
            let lit = format_vector(query_vec)?;
            Ok(Expr::cust_with_exprs(
                "$1 <=> $2::pdb.vector",
                [self.into(), Expr::val(lit).into()],
            ))
        }
        /// L2 vector distance (`<-> $1::pdb.vector`).
        fn try_l2_distance(self, query_vec: &[f32]) -> Result<SimpleExpr, ValidationError> {
            let lit = format_vector(query_vec)?;
            Ok(Expr::cust_with_exprs(
                "$1 <-> $2::pdb.vector",
                [self.into(), Expr::val(lit).into()],
            ))
        }
        /// Negative inner product vector distance (`<#> $1::pdb.vector`).
        fn try_inner_product(self, query_vec: &[f32]) -> Result<SimpleExpr, ValidationError> {
            let lit = format_vector(query_vec)?;
            Ok(Expr::cust_with_exprs(
                "$1 <#> $2::pdb.vector",
                [self.into(), Expr::val(lit).into()],
            ))
        }
        /// Unordered proximity (`lhs @@@ (a ## N ## b)`).
        fn pdb_proximity(self, left: &str, distance: u32, right: &str) -> SimpleExpr {
            let prox = Expr::cust_with_exprs(
                format!("($1 ## {distance} ## $2)"),
                [Expr::val(left).into(), Expr::val(right).into()],
            );
            let _ = binary;
            self.pdb_search(prox)
        }
    }

    impl ParadeDbExpr for Expr {}
    impl ParadeDbExpr for SimpleExpr {}
}

/// Lexical query builders, scoring (`ScoreVisibility`), snippets, and facets for SeaQuery 0.32.
pub mod search {
    use super::*;
    use crate::expr::ParadeDbExpr;
    use sea_query_paradedb::tokenizer::Tokenizer;
    fn quote_sql_string(s: &str) -> String {
        format!("'{}'", s.replace('\'', "''"))
    }

    /// Explicit BM25 score visibility policy required for `pdb.score()` projections.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ScoreVisibility {
        /// Index is private or BM25 corpus statistics are safe to expose.
        PrivateIndex,
        /// Refuse to project BM25 scores.
        Omit,
    }

    /// Maximum query string length accepted by `pdb.parse`.
    pub const MAX_PARSE_QUERY_LEN: usize = 512;

    /// Builds `pdb.all()`.
    #[must_use]
    pub fn all() -> SimpleExpr {
        Expr::cust("pdb.all()")
    }

    /// Builds `pdb.empty()`.
    #[must_use]
    pub fn empty() -> SimpleExpr {
        Expr::cust("pdb.empty()")
    }

    /// Builds `pdb.parse($1)` with length validation (`<= 512`) and optional `lenient => true`.
    pub fn parse(query: impl Into<String>, lenient: bool) -> Result<SimpleExpr, ValidationError> {
        let q = query.into();
        if q.trim().is_empty() {
            return Err(ValidationError::EmptyParseQuery);
        }
        if q.len() > MAX_PARSE_QUERY_LEN {
            return Err(ValidationError::ParseQueryTooLong {
                len: q.len(),
                max: MAX_PARSE_QUERY_LEN,
            });
        }
        if lenient {
            Ok(Expr::cust_with_exprs(
                "pdb.parse($1, lenient => true)",
                [Expr::val(q).into()],
            ))
        } else {
            Ok(Expr::cust_with_exprs(
                "pdb.parse($1)",
                [Expr::val(q).into()],
            ))
        }
    }

    /// Builds `pdb.phrase_prefix(ARRAY[...])`.
    pub fn phrase_prefix<I, S>(tokens: I) -> Result<SimpleExpr, ValidationError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let list: Vec<String> = tokens.into_iter().map(Into::into).collect();
        if list.is_empty() || list.iter().any(|t| t.trim().is_empty()) {
            return Err(ValidationError::EmptyTokenArray("pdb.phrase_prefix"));
        }
        let vals: Vec<Value> = list.into_iter().map(Value::from).collect();
        let arr = Value::Array(sea_query::ArrayType::String, Some(Box::new(vals)));
        Ok(Expr::cust_with_exprs(
            "pdb.phrase_prefix($1)",
            [Expr::val(arr).into()],
        ))
    }

    /// Builds a single-level `OR` multi-field search predicate.
    pub fn multi_match<I, C>(
        fields: I,
        text: impl Into<String>,
    ) -> Result<SimpleExpr, ValidationError>
    where
        I: IntoIterator<Item = C>,
        C: IntoColumnRef,
    {
        let q = text.into();
        if q.trim().is_empty() {
            return Err(ValidationError::EmptyQueryValue);
        }
        let cols: Vec<C> = fields.into_iter().collect();
        if cols.is_empty() {
            return Err(ValidationError::EmptyMultiMatchFields);
        }
        let mut iter = cols
            .into_iter()
            .map(|c| Expr::col(c).pdb_match_any(q.clone()));
        let mut acc = iter.next().expect("non-empty");
        for next in iter {
            acc = acc.or(next);
        }
        Ok(acc)
    }

    /// Builds `pdb.score(key)` only under [`ScoreVisibility::PrivateIndex`].
    pub fn score_with_visibility<C: IntoColumnRef>(
        key: C,
        visibility: ScoreVisibility,
    ) -> Result<SimpleExpr, ValidationError> {
        match visibility {
            ScoreVisibility::PrivateIndex => Ok(Expr::cust_with_exprs(
                "pdb.score($1)",
                [Expr::col(key).into()],
            )),
            ScoreVisibility::Omit => Err(ValidationError::ScoreOmittedByVisibility),
        }
    }

    /// Builds `pdb.snippet(col[, start_tag => ..., end_tag => ..., max_num_chars => ...])`.
    #[must_use]
    pub fn snippet<C: IntoColumnRef>(
        col: C,
        start_tag: Option<&str>,
        end_tag: Option<&str>,
        max_num_chars: Option<u32>,
    ) -> SimpleExpr {
        let mut args = vec!["$1".to_string()];
        if let Some(s) = start_tag {
            args.push(format!("start_tag => {}", quote_sql_string(s)));
        }
        if let Some(e) = end_tag {
            args.push(format!("end_tag => {}", quote_sql_string(e)));
        }
        if let Some(m) = max_num_chars {
            args.push(format!("max_num_chars => {m}"));
        }
        Expr::cust_with_exprs(
            format!("pdb.snippet({})", args.join(", ")),
            [Expr::col(col).into()],
        )
    }

    /// Emits `pdb.agg($1::jsonb)` for a JSON aggregation specification.
    #[must_use]
    pub fn agg(spec: &serde_json::Value) -> SimpleExpr {
        Expr::cust_with_exprs("pdb.agg($1::jsonb)", [Expr::val(spec.to_string()).into()])
    }

    /// Emits `'<text>'::<tokenizer>::text[]` for debugging tokenization.
    pub fn tokenize_preview(
        text: &str,
        tokenizer: &Tokenizer,
    ) -> Result<SimpleExpr, ValidationError> {
        let cast = tokenizer.to_sql_cast()?;
        Ok(Expr::cust(format!(
            "{}::{cast}::text[]",
            quote_sql_string(text)
        )))
    }
}

/// Pure-SQL `CREATE INDEX ... USING paradedb (...)` DDL builder for SeaORM 1.1.
pub mod indexing {
    use sea_query_paradedb::ValidationError;
    use sea_query_paradedb::json::JsonDynamicRules;
    use sea_query_paradedb::tokenizer::Tokenizer;

    /// Vector distance metric for ParadeDB vector index opclasses.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum VectorMetric {
        /// Cosine distance (`pdb.vector_cosine_ops`).
        Cosine,
        /// Euclidean L2 distance (`pdb.vector_l2_ops`).
        L2,
        /// Inner product (`pdb.vector_ip_ops`).
        InnerProduct,
    }

    impl VectorMetric {
        /// Returns the ParadeDB native vector opclass name.
        #[must_use]
        pub const fn opclass(self) -> &'static str {
            match self {
                Self::Cosine => "pdb.vector_cosine_ops",
                Self::L2 => "pdb.vector_l2_ops",
                Self::InnerProduct => "pdb.vector_ip_ops",
            }
        }
    }

    /// Builder for `CREATE INDEX [CONCURRENTLY] [IF NOT EXISTS] ... USING paradedb (...)`.
    #[derive(Debug, Clone)]
    pub struct ParadeDbIndex {
        name: String,
        table: Option<String>,
        key: Option<String>,
        concurrently: bool,
        if_not_exists: bool,
        fields: Vec<String>,
        where_sql: Option<String>,
    }

    impl ParadeDbIndex {
        /// Starts a `CREATE INDEX` builder.
        #[must_use]
        pub fn create(name: impl Into<String>) -> Self {
            Self {
                name: name.into(),
                table: None,
                key: None,
                concurrently: false,
                if_not_exists: false,
                fields: Vec::new(),
                where_sql: None,
            }
        }
        /// Sets the target table.
        #[must_use]
        pub fn on(mut self, table: impl Into<String>) -> Self {
            self.table = Some(table.into());
            self
        }
        /// Sets the unique key column.
        #[must_use]
        pub fn key(mut self, key: impl Into<String>) -> Self {
            self.key = Some(key.into());
            self
        }
        /// Enables `CONCURRENTLY`.
        #[must_use]
        pub const fn concurrently(mut self) -> Self {
            self.concurrently = true;
            self
        }
        /// Enables `IF NOT EXISTS`.
        #[must_use]
        pub const fn if_not_exists(mut self) -> Self {
            self.if_not_exists = true;
            self
        }
        /// Adds a plain column.
        #[must_use]
        pub fn col(mut self, col: impl AsRef<str>) -> Self {
            self.fields
                .push(format!("\"{}\"", col.as_ref().replace('"', "\"\"")));
            self
        }
        /// Adds a tokenized column `(col::pdb.<tokenizer>)`.
        pub fn tokenized_col(
            mut self,
            col: impl AsRef<str>,
            tok: &Tokenizer,
        ) -> Result<Self, ValidationError> {
            let cast = tok.to_sql_cast()?;
            self.fields.push(format!(
                "(\"{}\"::{cast})",
                col.as_ref().replace('"', "\"\"")
            ));
            Ok(self)
        }
        /// Adds a `pdb.json_dynamic(...)` JSON column.
        pub fn json_dynamic_col(
            mut self,
            col: impl AsRef<str>,
            rules: &JsonDynamicRules,
        ) -> Result<Self, ValidationError> {
            let cast = rules.to_sql_cast()?;
            self.fields.push(format!(
                "(\"{}\"::{cast})",
                col.as_ref().replace('"', "\"\"")
            ));
            Ok(self)
        }
        /// Adds a vector column with its ParadeDB opclass.
        #[must_use]
        pub fn vector_col(mut self, col: impl AsRef<str>, metric: VectorMetric) -> Self {
            self.fields.push(format!(
                "\"{}\" {}",
                col.as_ref().replace('"', "\"\""),
                metric.opclass()
            ));
            self
        }
        /// Adds a partial-index `WHERE` predicate.
        #[must_use]
        pub fn where_raw(mut self, sql: impl Into<String>) -> Self {
            self.where_sql = Some(sql.into());
            self
        }
        /// Renders the `CREATE INDEX ... USING paradedb (...)` SQL string.
        pub fn build_sql(&self) -> Result<String, ValidationError> {
            let table = self.table.as_deref().ok_or(ValidationError::MissingTable)?;
            if self.name.trim().is_empty() {
                return Err(ValidationError::InvalidIdentifier(
                    "index name cannot be empty".to_string(),
                ));
            }
            let mut cols = Vec::with_capacity(self.fields.len() + 1);
            if let Some(k) = &self.key {
                cols.push(format!("\"{}\"", k.replace('"', "\"\"")));
            }
            cols.extend(self.fields.iter().cloned());
            if cols.is_empty() {
                return Err(ValidationError::EmptyIndexFields);
            }
            let conc = if self.concurrently {
                " CONCURRENTLY"
            } else {
                ""
            };
            let ine = if self.if_not_exists {
                " IF NOT EXISTS"
            } else {
                ""
            };
            let where_part = match &self.where_sql {
                Some(w) => format!(" WHERE {w}"),
                None => String::new(),
            };
            Ok(format!(
                "CREATE INDEX{conc}{ine} \"{}\" ON \"{}\" USING paradedb ({}){where_part}",
                self.name.replace('"', "\"\""),
                table.replace('"', "\"\""),
                cols.join(", ")
            ))
        }
    }
}

/// SeaORM 1.1 [`ColumnTrait`] extension adding ParadeDB search and vector operators.
pub trait ParadeDbColumnExt: ColumnTrait {
    /// Emits `"table"."col" @@@ query`.
    fn pdb_search(&self, query: SimpleExpr) -> SimpleExpr {
        use crate::expr::ParadeDbExpr;
        Expr::col((self.entity_name(), *self)).pdb_search(query)
    }
    /// Emits `"table"."col" ||| query`.
    fn pdb_match_any(&self, query: impl Into<String>) -> SimpleExpr {
        use crate::expr::ParadeDbExpr;
        Expr::col((self.entity_name(), *self)).pdb_match_any(query)
    }
    /// Emits `"table"."col" &&& query`.
    fn pdb_match_all(&self, query: impl Into<String>) -> SimpleExpr {
        use crate::expr::ParadeDbExpr;
        Expr::col((self.entity_name(), *self)).pdb_match_all(query)
    }
    /// Emits `"table"."col" === token`.
    fn pdb_term(&self, token: impl Into<String>) -> SimpleExpr {
        use crate::expr::ParadeDbExpr;
        Expr::col((self.entity_name(), *self)).pdb_term(token)
    }
    /// Emits `"table"."col" ### phrase`.
    fn pdb_phrase(&self, phrase: impl Into<String>) -> SimpleExpr {
        use crate::expr::ParadeDbExpr;
        Expr::col((self.entity_name(), *self)).pdb_phrase(phrase)
    }
    /// Emits `"table"."col" @@@ pdb.parse(query)`.
    fn pdb_parse(
        &self,
        query: impl Into<String>,
        lenient: bool,
    ) -> Result<SimpleExpr, ValidationError> {
        use crate::expr::ParadeDbExpr;
        Ok(
            Expr::col((self.entity_name(), *self))
                .pdb_search(crate::search::parse(query, lenient)?),
        )
    }
    /// Emits `"table"."col" <=> '[...]'::pdb.vector(N)` cosine distance.
    fn pdb_cosine_distance(
        &self,
        vector: impl AsRef<[f32]>,
    ) -> Result<SimpleExpr, ValidationError> {
        use crate::expr::ParadeDbExpr;
        Expr::col((self.entity_name(), *self)).try_cosine_distance(vector.as_ref())
    }
    /// Emits `"table"."col" <-> '[...]'::pdb.vector(N)` L2 distance.
    fn pdb_l2_distance(&self, vector: impl AsRef<[f32]>) -> Result<SimpleExpr, ValidationError> {
        use crate::expr::ParadeDbExpr;
        Expr::col((self.entity_name(), *self)).try_l2_distance(vector.as_ref())
    }
    /// Emits `"table"."col" <#> '[...]'::pdb.vector(N)` negative inner product.
    fn pdb_inner_product(&self, vector: impl AsRef<[f32]>) -> Result<SimpleExpr, ValidationError> {
        use crate::expr::ParadeDbExpr;
        Expr::col((self.entity_name(), *self)).try_inner_product(vector.as_ref())
    }
}

impl<C: ColumnTrait> ParadeDbColumnExt for C {}

/// SeaORM 1.1 [`Select`] extension adding ParadeDB scoring and Top-K ordering.
pub trait ParadeDbSelectExt<E: EntityTrait>: Sized {
    /// Appends `pdb.score(key_col) AS <alias>` unless `ScoreVisibility::Omit` is selected.
    fn pdb_select_score(
        self,
        key_col: &str,
        alias: &str,
        visibility: search::ScoreVisibility,
    ) -> Result<Self, ValidationError>;

    /// Orders by `pdb.score(key_col) DESC, key_col ASC` with an explicit Top-K `limit`.
    fn pdb_order_by_score_desc_with_tiebreak(self, key_col: &str, limit: u64) -> Self;
}

impl<E: EntityTrait> ParadeDbSelectExt<E> for Select<E> {
    fn pdb_select_score(
        mut self,
        key_col: &str,
        alias: &str,
        visibility: search::ScoreVisibility,
    ) -> Result<Self, ValidationError> {
        let expr = search::score_with_visibility(sea_query::Alias::new(key_col), visibility)?;
        QuerySelect::query(&mut self).expr_as(expr, sea_query::Alias::new(alias));
        Ok(self)
    }

    fn pdb_order_by_score_desc_with_tiebreak(mut self, key_col: &str, limit: u64) -> Self {
        let expr = search::score_with_visibility(
            sea_query::Alias::new(key_col),
            search::ScoreVisibility::PrivateIndex,
        )
        .expect("PrivateIndex always emits pdb.score");
        QuerySelect::query(&mut self)
            .order_by_expr(expr, sea_query::Order::Desc)
            .order_by(sea_query::Alias::new(key_col), sea_query::Order::Asc)
            .limit(limit);
        self
    }
}

/// ParadeDB faceted aggregation (`pdb.agg`, `pdb.combine_agg`) helpers for SeaQuery 0.32.
pub mod facet {
    use super::*;
    use crate::expr::render_simple_expr;

    /// Visibility mode for `pdb.agg` / `pdb.combine_agg`.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum AggregateVisibility {
        /// Transaction-visible aggregate (`true`).
        Transaction,
        /// Fast approximate index-level aggregate (`false`).
        Approximate,
    }

    /// Emits `pdb.agg('<json>'[, false])` as a SeaQuery 0.32 [`SimpleExpr`].
    pub fn agg_raw(
        spec_json: &str,
        visibility: AggregateVisibility,
    ) -> Result<SimpleExpr, ValidationError> {
        let trimmed = spec_json.trim();
        if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
            return Err(ValidationError::InvalidAggSpec(
                "aggregate spec must be a JSON object".into(),
            ));
        }
        let escaped = trimmed.replace('\'', "''");
        let sql = match visibility {
            AggregateVisibility::Transaction => format!("pdb.agg('{escaped}')"),
            AggregateVisibility::Approximate => format!("pdb.agg('{escaped}', false)"),
        };
        Ok(SimpleExpr::Custom(sql))
    }

    /// Emits `pdb.agg('<json>'[, false]) OVER ()` as a windowed facet expression.
    pub fn agg_window(
        spec_json: &str,
        visibility: AggregateVisibility,
    ) -> Result<SimpleExpr, ValidationError> {
        let inner = agg_raw(spec_json, visibility)?;
        Ok(SimpleExpr::Custom(format!(
            "{} OVER ()",
            render_simple_expr(inner)
        )))
    }

    /// Emits `pdb.combine_agg(<expr>) OVER ()` for combining partitioned aggregates.
    pub fn combine_agg_window(inner: SimpleExpr) -> SimpleExpr {
        SimpleExpr::Custom(format!(
            "pdb.combine_agg({}) OVER ()",
            render_simple_expr(inner)
        ))
    }
}

/// Hybrid Reciprocal Rank Fusion (RRF) and linear score fusion SQL builders for SeaORM 1.1.
pub mod hybrid {
    use super::*;

    /// Builds a 2-branch Reciprocal Rank Fusion CTE combining lexical BM25 and vector ANN Top-K branches.
    #[allow(clippy::too_many_arguments)]
    pub fn rrf_two_branch_sql(
        table: &str,
        key_col: &str,
        text_col: &str,
        text_query: &str,
        vec_col: &str,
        query_vec: &[f32],
        k: u32,
        limit: u64,
    ) -> Result<String, ValidationError> {
        if table.trim().is_empty()
            || key_col.trim().is_empty()
            || text_col.trim().is_empty()
            || vec_col.trim().is_empty()
        {
            return Err(ValidationError::InvalidRrfConfig(
                "table, key_col, text_col, and vec_col must be non-empty".into(),
            ));
        }
        if k == 0 || limit == 0 {
            return Err(ValidationError::InvalidRrfConfig(
                "k and limit must be >= 1".into(),
            ));
        }
        if query_vec.is_empty() || query_vec.iter().any(|v| !v.is_finite()) {
            return Err(ValidationError::InvalidVector(
                "vector must be non-empty and finite".into(),
            ));
        }
        let vec_lit = format!(
            "[{}]",
            query_vec
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        );
        let table = table.replace('"', "\"\"");
        let key_col = key_col.replace('"', "\"\"");
        let text_col = text_col.replace('"', "\"\"");
        let vec_col = vec_col.replace('"', "\"\"");
        let q_esc = text_query.replace('\'', "''");
        Ok(format!(
            "WITH bm25 AS (SELECT \"{key_col}\", ROW_NUMBER() OVER (ORDER BY pdb.score(\"{key_col}\") DESC, \"{key_col}\" ASC) AS rnk FROM \"{table}\" WHERE \"{text_col}\" ||| '{q_esc}' ORDER BY pdb.score(\"{key_col}\") DESC, \"{key_col}\" ASC LIMIT {limit}), vec AS (SELECT \"{key_col}\", ROW_NUMBER() OVER (ORDER BY \"{vec_col}\" <=> '{vec_lit}'::pdb.vector({dim}) ASC NULLS LAST, \"{key_col}\" ASC) AS rnk FROM \"{table}\" WHERE pdb.all() ORDER BY \"{vec_col}\" <=> '{vec_lit}'::pdb.vector({dim}) ASC NULLS LAST, \"{key_col}\" ASC LIMIT {limit}) SELECT COALESCE(bm25.\"{key_col}\", vec.\"{key_col}\") AS \"{key_col}\", COALESCE(1.0 / ({k} + bm25.rnk), 0.0) + COALESCE(1.0 / ({k} + vec.rnk), 0.0) AS rrf_score FROM bm25 FULL OUTER JOIN vec ON bm25.\"{key_col}\" = vec.\"{key_col}\" ORDER BY rrf_score DESC, \"{key_col}\" ASC LIMIT {limit}",
            dim = query_vec.len(),
        ))
    }
}

/// SeaORM 1.1 migration helpers for `pg_search` extension and ParadeDB index DDL.
pub mod migration {
    use super::*;
    use sea_orm::ConnectionTrait;

    /// Ensures `CREATE EXTENSION IF NOT EXISTS pg_search` on the given SeaORM 1.1 connection.
    pub async fn ensure_pg_search_extension<C: ConnectionTrait>(
        db: &C,
    ) -> Result<(), ParadeDbError> {
        db.execute_unprepared("CREATE EXTENSION IF NOT EXISTS pg_search")
            .await?;
        Ok(())
    }

    /// Executes a [`indexing::ParadeDbIndex`] on a SeaORM 1.1 connection.
    pub async fn create_paradedb_index<C: ConnectionTrait>(
        db: &C,
        stmt: &indexing::ParadeDbIndex,
    ) -> Result<(), ParadeDbError> {
        let sql = stmt.build_sql()?;
        db.execute_unprepared(&sql).await?;
        Ok(())
    }

    /// Drops a ParadeDB index (`DROP INDEX [CONCURRENTLY] [IF EXISTS] "<name>"`).
    pub async fn drop_paradedb_index<C: ConnectionTrait>(
        db: &C,
        index_name: &str,
        concurrently: bool,
        if_exists: bool,
    ) -> Result<(), ParadeDbError> {
        if index_name.trim().is_empty() {
            return Err(
                ValidationError::InvalidIdentifier("index name cannot be empty".into()).into(),
            );
        }
        let conc = if concurrently { " CONCURRENTLY" } else { "" };
        let ie = if if_exists { " IF EXISTS" } else { "" };
        let sql = format!(
            "DROP INDEX{conc}{ie} \"{}\"",
            index_name.replace('"', "\"\"")
        );
        db.execute_unprepared(&sql).await?;
        Ok(())
    }
}

/// Commonly used imports for SeaORM 1.1 + ParadeDB.
pub mod prelude {
    pub use crate::expr::ParadeDbExpr;
    pub use crate::indexing::{ParadeDbIndex, VectorMetric};
    pub use crate::search::{self, ScoreVisibility};
    pub use crate::{ParadeDbColumnExt, ParadeDbError, ParadeDbSelectExt};
    pub use sea_query_paradedb::guc::{GucValue, ParadeDbGuc};
    pub use sea_query_paradedb::json::{JsonDynamicRule, JsonDynamicRules, JsonDynamicType};
    pub use sea_query_paradedb::tokenizer::Tokenizer;
}

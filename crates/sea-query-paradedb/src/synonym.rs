//! ParadeDB synonym table and synonym index DDL builders (`pdb.synonym_rule`).
//!
//! ```
//! use sea_query_paradedb::synonym::{SynonymIndexCreateStatement, SynonymTableCreateStatement};
//!
//! let table = SynonymTableCreateStatement::new("shop_synonyms")
//!     .if_not_exists()
//!     .build_sql()
//!     .unwrap();
//! let index = SynonymIndexCreateStatement::new("shop_synonyms_idx", "shop_synonyms")
//!     .build_sql()
//!     .unwrap();
//! assert!(table.contains("pdb.synonym_rule"));
//! assert!(index.contains("shop_synonyms"));
//! ```

use sea_query::{
    DynIden, Expr, IntoColumnRef, IntoIden, IntoTableRef, Query, QueryStatementBuilder, TableRef,
};

use crate::error::ValidationError;
use crate::indexing::{quote_iden, quote_str_ident, render_table_ref};
use crate::tokenizer::Tokenizer;

/// Builder for a ParadeDB synonym table:
/// `CREATE TABLE [IF NOT EXISTS] "table" ("id" SERIAL PRIMARY KEY, "rule" pdb.synonym_rule NOT NULL)`.
///
/// ```
/// use sea_query::Alias;
/// use sea_query_paradedb::synonym::SynonymTableCreateStatement;
///
/// let sql = SynonymTableCreateStatement::new(Alias::new("shop_synonyms"))
///     .if_not_exists()
///     .build_sql()
///     .unwrap();
/// assert!(sql.contains("pdb.synonym_rule"));
/// ```
#[derive(Debug, Clone)]
pub struct SynonymTableCreateStatement {
    table: TableRef,
    if_not_exists: bool,
    id_column: DynIden,
    rule_column: DynIden,
}

impl SynonymTableCreateStatement {
    /// Creates a synonym table builder for `table` with default `id` and `rule` columns.
    #[must_use]
    pub fn new<T: IntoTableRef>(table: T) -> Self {
        Self {
            table: table.into_table_ref(),
            if_not_exists: false,
            id_column: "id".into_iden(),
            rule_column: "rule".into_iden(),
        }
    }

    /// Emits `IF NOT EXISTS`.
    #[must_use]
    pub fn if_not_exists(mut self) -> Self {
        self.if_not_exists = true;
        self
    }

    /// Overrides the primary-key column name (default `"id"`).
    #[must_use]
    pub fn id_column<C: IntoIden>(mut self, column: C) -> Self {
        self.id_column = column.into_iden();
        self
    }

    /// Overrides the `pdb.synonym_rule` column name (default `"rule"`).
    #[must_use]
    pub fn rule_column<C: IntoIden>(mut self, column: C) -> Self {
        self.rule_column = column.into_iden();
        self
    }

    /// Renders PostgreSQL `CREATE TABLE` DDL for the synonym table.
    pub fn build_sql(&self) -> Result<String, ValidationError> {
        let mut sql = String::from("CREATE TABLE ");
        if self.if_not_exists {
            sql.push_str("IF NOT EXISTS ");
        }
        sql.push_str(&render_table_ref(&self.table));
        sql.push_str(" (");
        sql.push_str(&quote_iden(&self.id_column));
        sql.push_str(" SERIAL PRIMARY KEY, ");
        sql.push_str(&quote_iden(&self.rule_column));
        sql.push_str(" pdb.synonym_rule NOT NULL)");
        Ok(sql)
    }
}

/// Builder for `DROP TABLE [IF EXISTS] "table"`.
#[derive(Debug, Clone)]
pub struct SynonymTableDropStatement {
    table: TableRef,
    if_exists: bool,
}

impl SynonymTableDropStatement {
    /// Creates a synonym table drop builder.
    #[must_use]
    pub fn new<T: IntoTableRef>(table: T) -> Self {
        Self {
            table: table.into_table_ref(),
            if_exists: false,
        }
    }

    /// Emits `IF EXISTS`.
    #[must_use]
    pub fn if_exists(mut self) -> Self {
        self.if_exists = true;
        self
    }

    /// Renders PostgreSQL `DROP TABLE` DDL for the synonym table.
    #[must_use]
    pub fn build_sql(&self) -> String {
        let mut sql = String::from("DROP TABLE ");
        if self.if_exists {
            sql.push_str("IF EXISTS ");
        }
        sql.push_str(&render_table_ref(&self.table));
        sql
    }
}

/// Builder for a ParadeDB synonym index on a `pdb.synonym_rule` column:
/// `CREATE INDEX [CONCURRENTLY] [IF NOT EXISTS] "idx" ON "table" USING paradedb ("rule")`
/// or with a matching tokenizer cast:
/// `CREATE INDEX ... ON "table" USING paradedb (("rule"::pdb.simple('stemmer=english')))`.
#[derive(Debug, Clone)]
pub struct SynonymIndexCreateStatement {
    name: String,
    table: TableRef,
    if_not_exists: bool,
    concurrently: bool,
    rule_column: DynIden,
    tokenizer: Option<Tokenizer>,
}

impl SynonymIndexCreateStatement {
    /// Creates a synonym index builder with default `"rule"` column.
    #[must_use]
    pub fn new<T: IntoTableRef>(index_name: impl Into<String>, table: T) -> Self {
        Self {
            name: index_name.into(),
            table: table.into_table_ref(),
            if_not_exists: false,
            concurrently: false,
            rule_column: "rule".into_iden(),
            tokenizer: None,
        }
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

    /// Overrides the `pdb.synonym_rule` column name (default `"rule"`).
    #[must_use]
    pub fn rule_column<C: IntoIden>(mut self, column: C) -> Self {
        self.rule_column = column.into_iden();
        self
    }

    /// Attaches a tokenizer matching the target search field's tokenizer.
    #[must_use]
    pub fn with_tokenizer(mut self, tokenizer: Tokenizer) -> Self {
        self.tokenizer = Some(tokenizer);
        self
    }

    /// Returns whether `CONCURRENTLY` is enabled on this statement.
    #[must_use]
    pub const fn is_concurrent(&self) -> bool {
        self.concurrently
    }

    /// Validates and renders PostgreSQL `CREATE INDEX ... USING paradedb` DDL.
    pub fn build_sql(&self) -> Result<String, ValidationError> {
        if self.name.trim().is_empty() {
            return Err(ValidationError::MissingIndexName);
        }
        let col_sql = quote_iden(&self.rule_column);
        let field_sql = match &self.tokenizer {
            None => col_sql,
            Some(tok) => {
                let cast = tok.to_sql_cast()?;
                format!("({col_sql}::{cast})")
            }
        };

        let mut sql = String::from("CREATE INDEX ");
        if self.concurrently {
            sql.push_str("CONCURRENTLY ");
        }
        if self.if_not_exists {
            sql.push_str("IF NOT EXISTS ");
        }
        sql.push_str(&quote_str_ident(&self.name));
        sql.push_str(" ON ");
        sql.push_str(&render_table_ref(&self.table));
        sql.push_str(" USING paradedb (");
        sql.push_str(&field_sql);
        sql.push(')');
        Ok(sql)
    }
}

/// ParadeDB synonym expansion function (`pdb.expand`).
pub const FN_EXPAND: &str = "pdb.expand";

/// Builds a ParadeDB synonym expansion subquery:
/// `(SELECT pdb.expand($1, "rule") FROM "shop_synonyms")`.
///
/// Pass the returned [`crate::query::PdbQuery`] directly to `pdb_match_any`,
/// `pdb_match_all`, `pdb_phrase`, or `pdb_search`.
///
/// ```
/// use sea_query::{Alias, Expr, PostgresQueryBuilder, Query};
/// use sea_query_paradedb::expr::ParadeDbExpr;
/// use sea_query_paradedb::synonym::expand_subquery;
///
/// let expanded = expand_subquery("sneakers", Alias::new("rule"), Alias::new("shop_synonyms")).unwrap();
/// let (sql, _) = Query::select()
///     .column(Alias::new("id"))
///     .from(Alias::new("mock_items"))
///     .and_where(Expr::col(Alias::new("description")).pdb_search(expanded))
///     .build(PostgresQueryBuilder);
/// assert_eq!(
///     sql,
///     r#"SELECT "id" FROM "mock_items" WHERE "description" @@@ (SELECT pdb.expand($1, "rule") FROM "shop_synonyms")"#
/// );
/// ```
pub fn expand_subquery<C: IntoColumnRef, T: IntoTableRef>(
    query: impl Into<String>,
    rule_column: C,
    table: T,
) -> Result<crate::query::PdbQuery, ValidationError> {
    let query = crate::search::require_query_text(query.into())?;
    let expand_call = Expr::cust_with_exprs(
        format!("{FN_EXPAND}($1, $2)"),
        [Expr::val(query), Expr::col(rule_column)],
    );
    let mut select = Query::select();
    select.expr(expand_call).from(table);
    Ok(crate::query::PdbQuery::from_expr(Expr::SubQuery(
        None,
        Box::new(select.into_sub_query_statement()),
    )))
}

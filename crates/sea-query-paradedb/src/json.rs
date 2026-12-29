//! Dynamic JSON indexing (`pdb.json_dynamic`) and JSON key escaping helpers.
//!
//! `pdb.json_dynamic` is available in ParadeDB `0.28.4+`. Rules are evaluated in
//! order; the first matching rule wins. `fallback_tokenizer` must appear after all
//! `match_key` / `match_path` rules, and only `alias` may follow it.
//!
//! ```
//! use sea_query_paradedb::json::{JsonDynamicRules, JsonDynamicType};
//! use sea_query_paradedb::tokenizer::{SimpleOptions, Tokenizer};
//!
//! let rules = JsonDynamicRules::new()
//!     .match_key("*_count", JsonDynamicType::I64)
//!     .match_key("/.*_(code|sku)/", JsonDynamicType::literal())
//!     .match_path("inventory.*.id", JsonDynamicType::U64)
//!     .match_path("/metrics[.].*/", JsonDynamicType::F64)
//!     .fallback_tokenizer(Tokenizer::simple(SimpleOptions::default().stemmer("english")));
//!
//! let cast = rules.to_sql_cast().unwrap();
//! assert!(cast.starts_with("pdb.json_dynamic("));
//! assert!(cast.contains("'match_key(*_count)=i64'"));
//! ```

use crate::error::ValidationError;
use crate::tokenizer::{Tokenizer, quote_sql_string, validate_alias};

/// SQL cast type name for dynamic JSON indexing.
pub const PDB_TYPE_JSON_DYNAMIC: &str = "pdb.json_dynamic";

/// Target type or tokenizer assigned by a `pdb.json_dynamic` rule.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonDynamicType {
    /// Signed 64-bit integer (`i64`).
    I64,
    /// Unsigned 64-bit integer (`u64`).
    U64,
    /// 64-bit floating point (`f64`).
    F64,
    /// Boolean (`bool`).
    Bool,
    /// Date / timestamp (`date`).
    Date,
    /// A ParadeDB tokenizer (e.g. `literal`, `simple(stemmer=english)`).
    Tokenizer(Tokenizer),
}

impl JsonDynamicType {
    /// Convenience constructor for the `literal` tokenizer target.
    #[must_use]
    pub fn literal() -> Self {
        Self::Tokenizer(Tokenizer::literal(
            crate::tokenizer::LiteralOptions::default(),
        ))
    }

    /// Convenience constructor for any [`Tokenizer`] target.
    #[must_use]
    pub fn tokenizer(tokenizer: Tokenizer) -> Self {
        Self::Tokenizer(tokenizer)
    }

    /// Renders the right-hand side of a `pdb.json_dynamic` rule.
    pub fn to_rule_rhs(&self) -> Result<String, ValidationError> {
        match self {
            Self::I64 => Ok("i64".to_string()),
            Self::U64 => Ok("u64".to_string()),
            Self::F64 => Ok("f64".to_string()),
            Self::Bool => Ok("bool".to_string()),
            Self::Date => Ok("date".to_string()),
            Self::Tokenizer(tok) => tokenizer_to_dynamic_spec(tok),
        }
    }
}

/// Pattern kind in a `pdb.json_dynamic` rule.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonDynamicMatch {
    /// `match_key(<pattern>)` compares against the final key at any depth.
    MatchKey(String),
    /// `match_path(<pattern>)` compares against the full dotted path from root.
    MatchPath(String),
}

/// A single ordered match rule inside [`JsonDynamicRules`].
#[derive(Debug, Clone, PartialEq)]
pub struct JsonDynamicRule {
    /// Key or path pattern.
    pub pattern: JsonDynamicMatch,
    /// Assigned scalar type or tokenizer.
    pub target: JsonDynamicType,
}

impl JsonDynamicRule {
    /// Renders `match_key(...)=...` or `match_path(...)=...`.
    pub fn to_rule_string(&self) -> Result<String, ValidationError> {
        let (kind, pat) = match &self.pattern {
            JsonDynamicMatch::MatchKey(p) => ("match_key", p.as_str()),
            JsonDynamicMatch::MatchPath(p) => ("match_path", p.as_str()),
        };
        if pat.trim().is_empty() {
            return Err(ValidationError::InvalidJsonDynamicRule(format!(
                "{kind} pattern cannot be empty"
            )));
        }
        if pat.contains('=') {
            return Err(ValidationError::InvalidJsonDynamicRule(format!(
                "{kind} pattern {pat:?} cannot contain '='"
            )));
        }
        let rhs = self.target.to_rule_rhs()?;
        Ok(format!("{kind}({pat})={rhs}"))
    }
}

/// Builder for `pdb.json_dynamic(...)` index field casts (`pg_search` 0.28.4+).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JsonDynamicRules {
    rules: Vec<JsonDynamicRule>,
    fallback_tokenizer: Option<Tokenizer>,
    alias: Option<String>,
}

impl JsonDynamicRules {
    /// Creates an empty `pdb.json_dynamic` rule set.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends a `match_key(<pattern>)=<target>` rule.
    ///
    /// Rules are evaluated in insertion order; the first matching rule wins.
    #[must_use]
    pub fn match_key(mut self, pattern: impl Into<String>, target: JsonDynamicType) -> Self {
        self.rules.push(JsonDynamicRule {
            pattern: JsonDynamicMatch::MatchKey(pattern.into()),
            target,
        });
        self
    }

    /// Appends a `match_path(<pattern>)=<target>` rule.
    ///
    /// Rules are evaluated in insertion order; the first matching rule wins.
    #[must_use]
    pub fn match_path(mut self, pattern: impl Into<String>, target: JsonDynamicType) -> Self {
        self.rules.push(JsonDynamicRule {
            pattern: JsonDynamicMatch::MatchPath(pattern.into()),
            target,
        });
        self
    }

    /// Sets `fallback_tokenizer=<tokenizer>`.
    ///
    /// Always emitted after all `match_key` and `match_path` rules, and before `alias`.
    #[must_use]
    pub fn fallback_tokenizer(mut self, tokenizer: Tokenizer) -> Self {
        self.fallback_tokenizer = Some(tokenizer);
        self
    }

    /// Sets `alias=<name>` for the indexed JSON field.
    #[must_use]
    pub fn alias(mut self, alias: impl Into<String>) -> Self {
        self.alias = Some(alias.into());
        self
    }

    /// Returns the configured match rules.
    #[must_use]
    pub fn rules(&self) -> &[JsonDynamicRule] {
        &self.rules
    }

    /// Renders the SQL cast `pdb.json_dynamic('...', ...)`.
    pub fn to_sql_cast(&self) -> Result<String, ValidationError> {
        if self.rules.is_empty() && self.fallback_tokenizer.is_none() && self.alias.is_none() {
            return Err(ValidationError::InvalidJsonDynamicRule(
                "pdb.json_dynamic requires at least one rule, fallback_tokenizer, or alias"
                    .to_string(),
            ));
        }

        let mut args = Vec::with_capacity(
            self.rules.len()
                + usize::from(self.fallback_tokenizer.is_some())
                + usize::from(self.alias.is_some()),
        );

        for rule in &self.rules {
            let rendered = rule.to_rule_string()?;
            args.push(quote_sql_string(&rendered));
        }

        if let Some(fallback) = &self.fallback_tokenizer {
            let rhs = tokenizer_to_dynamic_spec(fallback)?;
            args.push(quote_sql_string(&format!("fallback_tokenizer={rhs}")));
        }

        if let Some(alias) = &self.alias {
            validate_alias(alias)?;
            args.push(quote_sql_string(&format!("alias={alias}")));
        }

        Ok(format!("{PDB_TYPE_JSON_DYNAMIC}({})", args.join(", ")))
    }
}

fn tokenizer_to_dynamic_spec(tokenizer: &Tokenizer) -> Result<String, ValidationError> {
    let cast = tokenizer.to_sql_cast()?;
    let stripped = cast.strip_prefix("pdb.").unwrap_or(&cast);
    if let Some((name, rest)) = stripped.split_once('(') {
        let inner = rest.strip_suffix(')').unwrap_or(rest).trim();
        let unquoted = inner
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .map(|s| s.replace("''", "'"))
            .unwrap_or_else(|| inner.to_string());
        if unquoted.is_empty() {
            Ok(name.to_string())
        } else {
            Ok(format!("{name}({unquoted})"))
        }
    } else {
        Ok(stripped.to_string())
    }
}

/// Escapes literal dots in a JSON key name for `pdb.parse` queries when the
/// JSON column was indexed with `expand_dots=false` (`pg_search` 0.28.5+).
///
/// ```
/// use sea_query_paradedb::json::escape_json_key_dots;
///
/// assert_eq!(escape_json_key_dots("a.b"), r"a\.b");
/// assert_eq!(escape_json_key_dots("metrics.cpu.load"), r"metrics\.cpu\.load");
/// ```
#[must_use]
pub fn escape_json_key_dots(key: &str) -> String {
    key.replace('\\', "\\\\").replace('.', "\\.")
}

/// Formats a `pdb.parse` field query targeting a JSON key with literal dots
/// under `expand_dots=false`.
///
/// ```
/// use sea_query_paradedb::json::json_literal_dot_query;
///
/// assert_eq!(json_literal_dot_query("metadata", "a.b", "hello"), r"metadata.a\.b:hello");
/// ```
#[must_use]
pub fn json_literal_dot_query(column: &str, literal_key: &str, query_value: &str) -> String {
    format!(
        "{column}.{}:{query_value}",
        escape_json_key_dots(literal_key)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenizer::SimpleOptions;

    #[test]
    fn renders_json_dynamic_cast() {
        let rules = JsonDynamicRules::new()
            .match_key("*_count", JsonDynamicType::I64)
            .match_key("/.*_(code|sku)/", JsonDynamicType::literal())
            .match_path("inventory.*.id", JsonDynamicType::U64)
            .match_path("/metrics[.].*/", JsonDynamicType::F64)
            .fallback_tokenizer(Tokenizer::simple(
                SimpleOptions::default().stemmer("english"),
            ))
            .alias("meta_dyn");

        let cast = rules.to_sql_cast().unwrap();
        assert_eq!(
            cast,
            "pdb.json_dynamic('match_key(*_count)=i64', 'match_key(/.*_(code|sku)/)=literal', 'match_path(inventory.*.id)=u64', 'match_path(/metrics[.].*/)=f64', 'fallback_tokenizer=simple(stemmer=english)', 'alias=meta_dyn')"
        );
    }

    #[test]
    fn rejects_empty_rules_and_invalid_patterns() {
        assert!(JsonDynamicRules::new().to_sql_cast().is_err());
        assert!(
            JsonDynamicRules::new()
                .match_key("", JsonDynamicType::I64)
                .to_sql_cast()
                .is_err()
        );
        assert!(
            JsonDynamicRules::new()
                .match_path("a=b", JsonDynamicType::Bool)
                .to_sql_cast()
                .is_err()
        );
    }
}

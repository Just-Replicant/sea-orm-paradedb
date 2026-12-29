//! V1-to-V2 ParadeDB SQL migration rewrite helpers.
//!
//! Rewrites deprecated ParadeDB V1 syntax (`USING bm25`, `paradedb.term`,
//! `paradedb.score`, `paradedb.snippet`, `paradedb.parse`, deprecated
//! `paradedb.*` maintenance functions) to the current `pdb.*` / `USING paradedb` API.
//!
//! ```
//! use sea_query_paradedb::migrate_v1::rewrite_v1_sql;
//!
//! let res = rewrite_v1_sql(
//!     "SELECT id, paradedb.score(id) FROM mock_items WHERE id @@@ paradedb.term('description', 'shoes')"
//! );
//! assert!(res.rewritten.contains("pdb.score(id)"));
//! assert!(res.rewritten.contains("description === 'shoes'"));
//! assert!(!res.applied_rules.is_empty());
//! ```

/// Result of rewriting a V1 ParadeDB SQL statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V1RewriteResult {
    /// Original SQL input.
    pub original: String,
    /// Rewritten SQL targeting the `pdb` / `USING paradedb` API.
    pub rewritten: String,
    /// Human-readable names of rewrite rules that matched.
    pub applied_rules: Vec<&'static str>,
    /// Advisory notes for manual follow-up (e.g. `text_fields` or fuzzy transposition defaults).
    pub notes: Vec<&'static str>,
}

/// Rewrites deprecated ParadeDB V1 SQL syntax to the current `pdb` API.
#[must_use]
pub fn rewrite_v1_sql(sql: &str) -> V1RewriteResult {
    let mut out = sql.to_string();
    let mut rules = Vec::new();
    let mut notes = Vec::new();

    if replace_ci(&mut out, "USING bm25", "USING paradedb") {
        rules.push("using_bm25_to_paradedb");
        if out.to_ascii_lowercase().contains("key_field") {
            notes.push("Remove legacy WITH (key_field = '...') and list the key column directly in USING paradedb (...).");
        }
        if out.to_ascii_lowercase().contains("text_fields") {
            notes.push("Move legacy text_fields tokenizer options into inline column casts such as (col::pdb.literal).");
        }
    }

    if rewrite_v1_two_arg_predicate(&mut out, "paradedb.term", "===") {
        rules.push("paradedb_term_to_operator");
    }
    if rewrite_v1_two_arg_predicate(&mut out, "paradedb.phrase", "###") {
        rules.push("paradedb_phrase_to_operator");
    }
    if rewrite_v1_two_arg_predicate(&mut out, "paradedb.match", "|||") {
        rules.push("paradedb_match_to_operator");
    }

    let fn_renames: &[(&str, &str, &'static str, Option<&'static str>)] = &[
        (
            "paradedb.score(",
            "pdb.score(",
            "paradedb_score_to_pdb",
            None,
        ),
        (
            "paradedb.snippet(",
            "pdb.snippet(",
            "paradedb_snippet_to_pdb",
            None,
        ),
        (
            "paradedb.snippets(",
            "pdb.snippets(",
            "paradedb_snippets_to_pdb",
            None,
        ),
        (
            "paradedb.snippet_positions(",
            "pdb.snippet_positions(",
            "paradedb_snippet_positions_to_pdb",
            None,
        ),
        (
            "paradedb.parse(",
            "pdb.parse(",
            "paradedb_parse_to_pdb",
            None,
        ),
        ("paradedb.all(", "pdb.all(", "paradedb_all_to_pdb", None),
        (
            "paradedb.regex(",
            "pdb.regex(",
            "paradedb_regex_to_pdb",
            None,
        ),
        (
            "paradedb.phrase_prefix(",
            "pdb.phrase_prefix(",
            "paradedb_phrase_prefix_to_pdb",
            None,
        ),
        (
            "paradedb.range_term(",
            "pdb.range_term(",
            "paradedb_range_term_to_pdb",
            None,
        ),
        (
            "paradedb.term_set(",
            "pdb.term_set(",
            "paradedb_term_set_to_pdb",
            None,
        ),
        (
            "paradedb.more_like_this(",
            "pdb.more_like_this(",
            "paradedb_mlt_to_pdb",
            None,
        ),
        ("paradedb.agg(", "pdb.agg(", "paradedb_agg_to_pdb", None),
        (
            "paradedb.fuzzy_term(",
            "pdb.fuzzy_term(",
            "paradedb_fuzzy_term_to_pdb",
            Some(
                "Verify transposition cost: legacy paradedb.fuzzy_term defaulted to 1 edit while pdb.fuzzy defaults to 2.",
            ),
        ),
        (
            "paradedb.version(",
            "pdb.version_info(",
            "paradedb_version_to_version_info",
            None,
        ),
        (
            "paradedb.index_info(",
            "pdb.index_info(",
            "paradedb_index_info_to_pdb",
            None,
        ),
        (
            "paradedb.schema_from_index(",
            "pdb.schema(",
            "paradedb_schema_to_pdb",
            None,
        ),
        (
            "paradedb.verify_index(",
            "pdb.verify_index(",
            "paradedb_verify_index_to_pdb",
            None,
        ),
        (
            "paradedb.verify_all_indexes(",
            "pdb.verify_all_indexes(",
            "paradedb_verify_all_indexes_to_pdb",
            None,
        ),
        (
            "paradedb.index_segments(",
            "pdb.index_segments(",
            "paradedb_index_segments_to_pdb",
            None,
        ),
    ];

    for (from, to, rule_name, note) in fn_renames {
        if replace_ci(&mut out, from, to) {
            rules.push(rule_name);
            if let Some(n) = note {
                notes.push(n);
            }
        }
    }

    V1RewriteResult {
        original: sql.to_string(),
        rewritten: out,
        applied_rules: rules,
        notes,
    }
}

fn replace_ci(haystack: &mut String, needle: &str, replacement: &str) -> bool {
    let lower_needle = needle.to_ascii_lowercase();
    let mut changed = false;
    let mut search_from = 0;
    while let Some(pos) = haystack[search_from..]
        .to_ascii_lowercase()
        .find(&lower_needle)
    {
        let abs = search_from + pos;
        haystack.replace_range(abs..abs + needle.len(), replacement);
        search_from = abs + replacement.len();
        changed = true;
    }
    changed
}

fn rewrite_v1_two_arg_predicate(sql: &mut String, fn_name: &str, op: &str) -> bool {
    let mut changed = false;
    let lower_fn = format!("{}(", fn_name.to_ascii_lowercase());
    let mut search_from = 0;

    while let Some(rel_pos) = sql[search_from..].to_ascii_lowercase().find(&lower_fn) {
        let fn_start = search_from + rel_pos;
        let args_start = fn_start + lower_fn.len();
        let Some(close_rel) = find_matching_paren(&sql[args_start..]) else {
            break;
        };
        let args_str = &sql[args_start..args_start + close_rel];
        let Some((field_raw, val_raw)) = split_two_sql_args(args_str) else {
            search_from = args_start;
            continue;
        };
        let field = field_raw
            .trim()
            .strip_prefix('\'')
            .and_then(|s| s.strip_suffix('\''))
            .map(str::trim);
        let Some(field_ident) = field.filter(|f| !f.is_empty()) else {
            search_from = args_start;
            continue;
        };

        let prefix = sql[..fn_start].trim_end();
        if let Some(before_op) = prefix.strip_suffix("@@@") {
            let before_lhs = before_op.trim_end();
            let lhs_start = before_lhs
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '"'))
                .map_or(0, |i| i + 1);
            let replacement = format!("{field_ident} {op} {}", val_raw.trim());
            let fn_end = args_start + close_rel + 1;
            sql.replace_range(lhs_start..fn_end, &replacement);
            search_from = lhs_start + replacement.len();
            changed = true;
        } else {
            search_from = args_start + close_rel + 1;
        }
    }

    changed
}

fn find_matching_paren(s: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut in_quote = false;
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                if in_quote && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_quote = !in_quote;
            }
            b'(' if !in_quote => depth += 1,
            b')' if !in_quote => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn split_two_sql_args(args: &str) -> Option<(&str, &str)> {
    let mut in_quote = false;
    let mut depth = 0usize;
    let bytes = args.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\'' => {
                if in_quote && i + 1 < bytes.len() && bytes[i + 1] == b'\'' {
                    i += 2;
                    continue;
                }
                in_quote = !in_quote;
            }
            b'(' if !in_quote => depth += 1,
            b')' if !in_quote => depth = depth.saturating_sub(1),
            b',' if !in_quote && depth == 0 => {
                let first = &args[..i];
                let rest = &args[i + 1..];
                return Some((first, rest));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

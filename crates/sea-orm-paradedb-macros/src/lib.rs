//! Procedural macros for `sea-orm-paradedb`.
//!
//! Provides:
//! - `#[derive(ParadeDbSearchResult)]` — projection aliases for score, explain_score, snippets, distance, facet, and rrf_score.
//! - `#[derive(ParadeDbIndex)]` — generates `ParadeDbIndexCreateStatement` DDL from struct field attributes.
//! - `#[derive(ParadeDbEntity)]` — generates `ParadeDbEntityDefaults` (key, default text, default vector columns).

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use proc_macro::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, LitInt, LitStr, parse_macro_input};

/// Derives `sea_orm_paradedb::search_result::ParadeDbSearchResult` for a named struct.
///
/// Supported field attributes:
/// - `#[paradedb(score)]`
/// - `#[paradedb(explain_score)]`
/// - `#[paradedb(snippet)]`
/// - `#[paradedb(snippets)]`
/// - `#[paradedb(snippet_positions)]`
/// - `#[paradedb(distance)]`
/// - `#[paradedb(facet)]`
/// - `#[paradedb(rrf_score)]`
#[proc_macro_derive(ParadeDbSearchResult, attributes(paradedb))]
pub fn derive_paradedb_search_result(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand_search_result(input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Derives a ParadeDB index DDL builder (`paradedb_index()` and `paradedb_index_sql()`)
/// on a struct or SeaORM entity model.
///
/// Struct-level attribute (required):
/// `#[paradedb_index(name = "search_idx", table = "mock_items"[, partial = "in_stock = true"][, partition_by = "category"])]`
///
/// Field-level `#[paradedb(...)]` attributes:
/// - `key` — unique key column (at most one)
/// - `literal` — index with `pdb.literal`
/// - `tokenizer = "simple" | "simple(stemmer=english)" | "unicode_words" | "whitespace" | "literal_normalized" | "ngram" | "edge_ngram" | "icu" | "source_code"`
/// - `columnar` — enable `columnar=true` on the tokenizer
/// - `alias = "name"` — attach a field alias
/// - `json` — index a JSON/JSONB column
/// - `json_dynamic` — index a JSON/JSONB column with `pdb.json_dynamic(...)` rules (`match_key = "pat=type"`, `match_path = "pat=type"`, `fallback = "simple(stemmer=english)"`)
/// - `vector(metric = "cosine" | "l2" | "inner_product", dimensions = N)` — vector field (at most one)
/// - `partition_by` — add this field to `WITH (partition_by = ...)`
/// - `partial = "<sql predicate>"` — add a partial-index `WHERE` predicate
/// - `skip` — omit this field from the index
#[proc_macro_derive(ParadeDbIndex, attributes(paradedb_index, paradedb))]
pub fn derive_paradedb_index(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand_index(input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

/// Derives `sea_orm_paradedb::entity_ext::ParadeDbEntityDefaults` for a struct.
///
/// Mark fields with:
/// - `#[paradedb(key)]` (required)
/// - `#[paradedb(default_text)]` (optional)
/// - `#[paradedb(default_vector)]` (optional)
#[proc_macro_derive(ParadeDbEntity, attributes(paradedb))]
pub fn derive_paradedb_entity(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand_entity(input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

fn expand_search_result(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = &input.ident;
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "ParadeDbSearchResult can only be derived for structs",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "ParadeDbSearchResult requires named fields",
        ));
    };

    let mut score = None;
    let mut explain_score = None;
    let mut snippet = None;
    let mut snippets = None;
    let mut snippet_positions = None;
    let mut distance = None;
    let mut facet = None;
    let mut rrf_score = None;

    for field in &fields.named {
        let ident = field.ident.as_ref().expect("named field");
        for attr in &field.attrs {
            if !attr.path().is_ident("paradedb") {
                continue;
            }
            attr.parse_nested_meta(|meta| {
                let slot = if meta.path.is_ident("score") {
                    &mut score
                } else if meta.path.is_ident("explain_score") {
                    &mut explain_score
                } else if meta.path.is_ident("snippet") {
                    &mut snippet
                } else if meta.path.is_ident("snippets") {
                    &mut snippets
                } else if meta.path.is_ident("snippet_positions") {
                    &mut snippet_positions
                } else if meta.path.is_ident("distance") {
                    &mut distance
                } else if meta.path.is_ident("facet") {
                    &mut facet
                } else if meta.path.is_ident("rrf_score") {
                    &mut rrf_score
                } else {
                    return Err(meta.error(
                        "unknown paradedb attribute; expected score, explain_score, snippet, snippets, snippet_positions, distance, facet, or rrf_score",
                    ));
                };
                if slot.is_some() {
                    return Err(meta.error("duplicate paradedb projection attribute"));
                }
                *slot = Some(ident.to_string());
                Ok(())
            })?;
        }
    }

    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    let score_fn = alias_fn("pdb_score_alias", score.as_deref());
    let explain_fn = alias_fn("pdb_explain_score_alias", explain_score.as_deref());
    let snippet_fn = alias_fn("pdb_snippet_alias", snippet.as_deref());
    let snippets_fn = alias_fn("pdb_snippets_alias", snippets.as_deref());
    let positions_fn = alias_fn("pdb_snippet_positions_alias", snippet_positions.as_deref());
    let distance_fn = alias_fn("pdb_distance_alias", distance.as_deref());
    let facet_fn = alias_fn("pdb_facet_alias", facet.as_deref());
    let rrf_fn = alias_fn("pdb_rrf_score_alias", rrf_score.as_deref());

    Ok(quote! {
        impl #impl_generics ::sea_orm_paradedb::search_result::ParadeDbSearchResult
            for #name #ty_generics #where_clause
        {
            #score_fn
            #explain_fn
            #snippet_fn
            #snippets_fn
            #positions_fn
            #distance_fn
            #facet_fn
            #rrf_fn
        }
    })
}

fn expand_index(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = &input.ident;
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "ParadeDbIndex can only be derived for structs",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "ParadeDbIndex requires named fields",
        ));
    };

    let mut index_name: Option<String> = None;
    let mut table_name: Option<String> = None;
    let mut partial_clauses: Vec<String> = Vec::new();
    let mut partition_cols: Vec<String> = Vec::new();

    for attr in &input.attrs {
        if !attr.path().is_ident("paradedb_index") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("name") {
                let lit: LitStr = meta.value()?.parse()?;
                index_name = Some(lit.value());
            } else if meta.path.is_ident("table") {
                let lit: LitStr = meta.value()?.parse()?;
                table_name = Some(lit.value());
            } else if meta.path.is_ident("partial") {
                let lit: LitStr = meta.value()?.parse()?;
                partial_clauses.push(lit.value());
            } else if meta.path.is_ident("partition_by") {
                let lit: LitStr = meta.value()?.parse()?;
                for col in lit.value().split(',').map(str::trim).filter(|s| !s.is_empty()) {
                    partition_cols.push(col.to_string());
                }
            } else {
                return Err(meta.error("unknown paradedb_index attribute; expected name, table, partial, or partition_by"));
            }
            Ok(())
        })?;
    }

    let index_name = index_name.ok_or_else(|| {
        syn::Error::new_spanned(
            &input.ident,
            r#"ParadeDbIndex requires #[paradedb_index(name = "...", table = "...")]"#,
        )
    })?;
    let table_name = table_name.ok_or_else(|| {
        syn::Error::new_spanned(
            &input.ident,
            r#"ParadeDbIndex requires #[paradedb_index(name = "...", table = "...")]"#,
        )
    })?;

    let mut key_col: Option<String> = None;
    let mut vector_count = 0usize;
    let mut field_stmts: Vec<proc_macro2::TokenStream> = Vec::new();
    let mut vector_stmts: Vec<proc_macro2::TokenStream> = Vec::new();

    for field in &fields.named {
        let ident = field.ident.as_ref().expect("named field");
        let col_name = ident.to_string();
        let mut is_key = false;
        let mut is_skip = false;
        let mut is_literal = false;
        let mut is_columnar = false;
        let mut is_json = false;
        let mut tokenizer_spec: Option<String> = None;
        let mut alias_spec: Option<String> = None;
        let mut vector_spec: Option<(String, u32)> = None;
        let mut json_dyn_keys: Vec<(String, String)> = Vec::new();
        let mut json_dyn_paths: Vec<(String, String)> = Vec::new();
        let mut json_dyn_fallback: Option<String> = None;
        let mut has_json_dyn = false;
        let mut has_any_paradedb_attr = false;

        for attr in &field.attrs {
            if !attr.path().is_ident("paradedb") {
                continue;
            }
            has_any_paradedb_attr = true;
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("key") {
                    is_key = true;
                } else if meta.path.is_ident("skip") {
                    is_skip = true;
                } else if meta.path.is_ident("literal") {
                    is_literal = true;
                } else if meta.path.is_ident("columnar") {
                    is_columnar = true;
                } else if meta.path.is_ident("json") {
                    is_json = true;
                } else if meta.path.is_ident("partition_by") {
                    partition_cols.push(col_name.clone());
                } else if meta.path.is_ident("partial") {
                    let lit: LitStr = meta.value()?.parse()?;
                    partial_clauses.push(lit.value());
                } else if meta.path.is_ident("tokenizer") {
                    let lit: LitStr = meta.value()?.parse()?;
                    tokenizer_spec = Some(lit.value());
                } else if meta.path.is_ident("alias") {
                    let lit: LitStr = meta.value()?.parse()?;
                    alias_spec = Some(lit.value());
                } else if meta.path.is_ident("json_dynamic") {
                    has_json_dyn = true;
                    if meta.input.peek(syn::token::Paren) {
                        meta.parse_nested_meta(|inner| {
                            if inner.path.is_ident("match_key") {
                                let lit: LitStr = inner.value()?.parse()?;
                                let val = lit.value();
                                let (pat, ty) = val.split_once('=').ok_or_else(|| {
                                    inner.error(r#"match_key expects "pattern=type" (e.g. "*_count=i64")"#)
                                })?;
                                json_dyn_keys.push((pat.to_string(), ty.to_string()));
                            } else if inner.path.is_ident("match_path") {
                                let lit: LitStr = inner.value()?.parse()?;
                                let val = lit.value();
                                let (pat, ty) = val.split_once('=').ok_or_else(|| {
                                    inner.error(r#"match_path expects "pattern=type" (e.g. "a.*.id=u64")"#)
                                })?;
                                json_dyn_paths.push((pat.to_string(), ty.to_string()));
                            } else if inner.path.is_ident("fallback") {
                                let lit: LitStr = inner.value()?.parse()?;
                                json_dyn_fallback = Some(lit.value());
                            } else {
                                return Err(inner.error("unknown json_dynamic option; expected match_key, match_path, or fallback"));
                            }
                            Ok(())
                        })?;
                    }
                } else if meta.path.is_ident("vector") {
                    let mut metric: Option<String> = None;
                    let mut dims: Option<u32> = None;
                    meta.parse_nested_meta(|inner| {
                        if inner.path.is_ident("metric") {
                            let lit: LitStr = inner.value()?.parse()?;
                            metric = Some(lit.value());
                        } else if inner.path.is_ident("dimensions") {
                            let lit: LitInt = inner.value()?.parse()?;
                            dims = Some(lit.base10_parse()?);
                        } else {
                            return Err(inner.error("unknown vector option; expected metric or dimensions"));
                        }
                        Ok(())
                    })?;
                    let m = metric.ok_or_else(|| meta.error("vector(...) requires metric = \"cosine\" | \"l2\" | \"inner_product\""))?;
                    let d = dims.ok_or_else(|| meta.error("vector(...) requires dimensions = N"))?;
                    if d == 0 {
                        return Err(meta.error("vector dimensions must be >= 1"));
                    }
                    vector_spec = Some((m, d));
                } else {
                    return Err(meta.error("unknown paradedb index field attribute"));
                }
                Ok(())
            })?;
        }

        if is_skip || !has_any_paradedb_attr {
            continue;
        }
        if is_literal && tokenizer_spec.is_some() {
            return Err(syn::Error::new_spanned(
                ident,
                "cannot combine #[paradedb(literal)] and #[paradedb(tokenizer = ...)]",
            ));
        }
        if vector_spec.is_some()
            && (is_literal || tokenizer_spec.is_some() || has_json_dyn || is_json)
        {
            return Err(syn::Error::new_spanned(
                ident,
                "vector field cannot be combined with text/json tokenizer attributes",
            ));
        }
        if is_key {
            if key_col.is_some() {
                return Err(syn::Error::new_spanned(
                    ident,
                    "duplicate #[paradedb(key)] attribute; only one key column is allowed",
                ));
            }
            key_col = Some(col_name.clone());
            continue;
        }

        if let Some((metric_str, _dims)) = vector_spec {
            vector_count += 1;
            if vector_count > 1 {
                return Err(syn::Error::new_spanned(
                    ident,
                    "ParadeDB allows at most one vector field per index",
                ));
            }
            let metric_tokens = match metric_str.as_str() {
                "cosine" => quote!(::sea_orm_paradedb::indexing::VectorMetric::Cosine),
                "l2" => quote!(::sea_orm_paradedb::indexing::VectorMetric::L2),
                "inner_product" => quote!(::sea_orm_paradedb::indexing::VectorMetric::InnerProduct),
                other => {
                    return Err(syn::Error::new_spanned(
                        ident,
                        format!(
                            "unknown vector metric {other:?}; expected cosine, l2, or inner_product"
                        ),
                    ));
                }
            };
            vector_stmts.push(quote! {
                .vector(::sea_orm_paradedb::indexing::VectorField::col(#col_name, #metric_tokens))
            });
            continue;
        }

        if has_json_dyn {
            let mut rule_calls = Vec::new();
            for (pat, ty) in json_dyn_keys {
                let ty_tok = json_dynamic_type_tokens(ident, &ty)?;
                rule_calls.push(quote!(.match_key(#pat, #ty_tok)));
            }
            for (pat, ty) in json_dyn_paths {
                let ty_tok = json_dynamic_type_tokens(ident, &ty)?;
                rule_calls.push(quote!(.match_path(#pat, #ty_tok)));
            }
            if let Some(fb) = json_dyn_fallback {
                let fb_tok = tokenizer_tokens(ident, &fb, false, None)?;
                rule_calls.push(quote!(.fallback_tokenizer(#fb_tok)));
            }
            if let Some(a) = alias_spec {
                rule_calls.push(quote!(.alias(#a)));
            }
            field_stmts.push(quote! {
                .field(::sea_orm_paradedb::indexing::ParadeDbField::json_dynamic(
                    #col_name,
                    ::sea_orm_paradedb::json::JsonDynamicRules::new() #(#rule_calls)*
                ))
            });
            continue;
        }

        if is_literal {
            let mut opts = quote!(::sea_orm_paradedb::tokenizer::LiteralOptions::default());
            if let Some(a) = &alias_spec {
                opts = quote!(#opts.alias(#a));
            }
            if is_columnar {
                opts = quote!(#opts.field_options(::sea_orm_paradedb::tokenizer::FieldOptions::default().columnar(true)));
            }
            field_stmts.push(quote! {
                .field(::sea_orm_paradedb::indexing::ParadeDbField::col(#col_name).with_tokenizer(::sea_orm_paradedb::tokenizer::Tokenizer::literal(#opts)))
            });
            continue;
        }

        if let Some(tok_str) = tokenizer_spec {
            let tok_expr = tokenizer_tokens(ident, &tok_str, is_columnar, alias_spec.as_deref())?;
            field_stmts.push(quote! {
                .field(::sea_orm_paradedb::indexing::ParadeDbField::col(#col_name).with_tokenizer(#tok_expr))
            });
            continue;
        }

        if is_json || is_columnar {
            field_stmts.push(quote! {
                .field(::sea_orm_paradedb::indexing::ParadeDbField::col(#col_name))
            });
        }
    }

    let key_stmt = match key_col {
        Some(k) => quote!(.key(#k)),
        None => quote!(),
    };
    let partition_stmt = if partition_cols.is_empty() {
        quote!()
    } else {
        quote!(.partition_by([#(#partition_cols),*]))
    };
    let partial_stmts: Vec<_> = partial_clauses
        .iter()
        .map(|sql| quote!(.and_where(::sea_query::Expr::cust(#sql))))
        .collect();

    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics #name #ty_generics #where_clause {
            /// Builds the [`::sea_orm_paradedb::indexing::ParadeDbIndexCreateStatement`] derived from `#[paradedb_index]` and `#[paradedb]` attributes.
            #[must_use]
            pub fn paradedb_index() -> ::sea_orm_paradedb::indexing::ParadeDbIndexCreateStatement {
                ::sea_orm_paradedb::indexing::ParadeDbIndex::create(#index_name)
                    .on(#table_name)
                    #key_stmt
                    #(#field_stmts)*
                    #(#vector_stmts)*
                    #partition_stmt
                    #(#partial_stmts)*
            }

            /// Renders the `CREATE INDEX ... USING paradedb (...)` SQL string.
            pub fn paradedb_index_sql() -> ::core::result::Result<String, ::sea_orm_paradedb::ValidationError> {
                Self::paradedb_index().build_sql()
            }
        }
    })
}

fn json_dynamic_type_tokens(
    span_ident: &syn::Ident,
    ty: &str,
) -> syn::Result<proc_macro2::TokenStream> {
    match ty.trim() {
        "i64" => Ok(quote!(::sea_orm_paradedb::json::JsonDynamicType::I64)),
        "u64" => Ok(quote!(::sea_orm_paradedb::json::JsonDynamicType::U64)),
        "f64" => Ok(quote!(::sea_orm_paradedb::json::JsonDynamicType::F64)),
        "bool" => Ok(quote!(::sea_orm_paradedb::json::JsonDynamicType::Bool)),
        "date" => Ok(quote!(::sea_orm_paradedb::json::JsonDynamicType::Date)),
        other => {
            let tok = tokenizer_tokens(span_ident, other, false, None)?;
            Ok(quote!(::sea_orm_paradedb::json::JsonDynamicType::Tokenizer(#tok)))
        }
    }
}

fn tokenizer_tokens(
    span_ident: &syn::Ident,
    spec: &str,
    columnar: bool,
    alias: Option<&str>,
) -> syn::Result<proc_macro2::TokenStream> {
    let trimmed = spec.trim();
    let (name, args) = if let Some((n, rest)) = trimmed.split_once('(') {
        (n.trim(), rest.strip_suffix(')').unwrap_or(rest).trim())
    } else {
        (trimmed, "")
    };
    let mut field_opts = quote!(::sea_orm_paradedb::tokenizer::FieldOptions::default());
    if columnar {
        field_opts = quote!(#field_opts.columnar(true));
    }
    let apply_common = |mut opts: proc_macro2::TokenStream| {
        if let Some(a) = alias {
            opts = quote!(#opts.alias(#a));
        }
        if columnar {
            opts = quote!(#opts.field_options(#field_opts));
        }
        opts
    };
    match name {
        "literal" => {
            let opts = apply_common(quote!(
                ::sea_orm_paradedb::tokenizer::LiteralOptions::default()
            ));
            Ok(quote!(::sea_orm_paradedb::tokenizer::Tokenizer::literal(#opts)))
        }
        "literal_normalized" => {
            let opts = apply_common(quote!(
                ::sea_orm_paradedb::tokenizer::LiteralNormalizedOptions::default()
            ));
            Ok(quote!(::sea_orm_paradedb::tokenizer::Tokenizer::literal_normalized(#opts)))
        }
        "simple" => {
            let mut opts = quote!(::sea_orm_paradedb::tokenizer::SimpleOptions::default());
            for kv in args.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                if let Some((k, v)) = kv.split_once('=') {
                    let v = v.trim();
                    if k.trim() == "stemmer" {
                        opts = quote!(#opts.stemmer(#v));
                    }
                }
            }
            let opts = apply_common(opts);
            Ok(quote!(::sea_orm_paradedb::tokenizer::Tokenizer::simple(#opts)))
        }
        "unicode_words" => {
            let opts = apply_common(quote!(
                ::sea_orm_paradedb::tokenizer::UnicodeWordsOptions::default()
            ));
            Ok(quote!(::sea_orm_paradedb::tokenizer::Tokenizer::unicode_words(#opts)))
        }
        "whitespace" => {
            let opts = apply_common(quote!(
                ::sea_orm_paradedb::tokenizer::WhitespaceOptions::default()
            ));
            Ok(quote!(::sea_orm_paradedb::tokenizer::Tokenizer::whitespace(#opts)))
        }
        "icu" => {
            let opts = apply_common(quote!(::sea_orm_paradedb::tokenizer::IcuOptions::default()));
            Ok(quote!(::sea_orm_paradedb::tokenizer::Tokenizer::icu(#opts)))
        }
        "source_code" => {
            let opts = apply_common(quote!(
                ::sea_orm_paradedb::tokenizer::SourceCodeOptions::default()
            ));
            Ok(quote!(::sea_orm_paradedb::tokenizer::Tokenizer::source_code(#opts)))
        }
        other => Err(syn::Error::new_spanned(
            span_ident,
            format!("unsupported tokenizer {other:?} in #[paradedb(tokenizer = ...)]"),
        )),
    }
}

fn expand_entity(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
    let name = &input.ident;
    let Data::Struct(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "ParadeDbEntity can only be derived for structs",
        ));
    };
    let Fields::Named(fields) = &data.fields else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "ParadeDbEntity requires named fields",
        ));
    };

    let mut key_col: Option<String> = None;
    let mut default_text: Option<String> = None;
    let mut default_vector: Option<String> = None;

    for field in &fields.named {
        let ident = field.ident.as_ref().expect("named field");
        for attr in &field.attrs {
            if !attr.path().is_ident("paradedb") {
                continue;
            }
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("key") {
                    if key_col.is_some() {
                        return Err(meta.error("duplicate #[paradedb(key)] attribute"));
                    }
                    key_col = Some(ident.to_string());
                } else if meta.path.is_ident("default_text") {
                    if default_text.is_some() {
                        return Err(meta.error("duplicate #[paradedb(default_text)] attribute"));
                    }
                    default_text = Some(ident.to_string());
                } else if meta.path.is_ident("default_vector") {
                    if default_vector.is_some() {
                        return Err(meta.error("duplicate #[paradedb(default_vector)] attribute"));
                    }
                    default_vector = Some(ident.to_string());
                } else {
                    return Err(meta.error("unknown ParadeDbEntity attribute; expected key, default_text, or default_vector"));
                }
                Ok(())
            })?;
        }
    }

    let key_col = key_col.ok_or_else(|| {
        syn::Error::new_spanned(
            &input.ident,
            "ParadeDbEntity requires one #[paradedb(key)] field",
        )
    })?;
    let text_expr = match default_text {
        Some(t) => quote!(Some(#t)),
        None => quote!(None),
    };
    let vec_expr = match default_vector {
        Some(v) => quote!(Some(#v)),
        None => quote!(None),
    };
    let (impl_generics, ty_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        impl #impl_generics ::sea_orm_paradedb::entity_ext::ParadeDbEntityDefaults
            for #name #ty_generics #where_clause
        {
            const KEY_COLUMN: &'static str = #key_col;
            const DEFAULT_TEXT_COLUMN: Option<&'static str> = #text_expr;
            const DEFAULT_VECTOR_COLUMN: Option<&'static str> = #vec_expr;
        }
    })
}

fn alias_fn(method: &str, alias: Option<&str>) -> proc_macro2::TokenStream {
    let method = syn::Ident::new(method, proc_macro2::Span::call_site());
    match alias {
        Some(alias) => quote! {
            fn #method() -> Option<&'static str> {
                Some(#alias)
            }
        },
        None => quote! {
            fn #method() -> Option<&'static str> {
                None
            }
        },
    }
}

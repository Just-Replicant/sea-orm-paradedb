//! Procedural macros for `sea-orm-paradedb`.
//!
//! Enable this crate through `sea-orm-paradedb` with the `macros` feature.
//! Pair `#[derive(ParadeDbSearchResult)]` with SeaORM's `FromQueryResult`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use proc_macro::TokenStream;
use quote::quote;
use syn::{Data, DeriveInput, Fields, parse_macro_input};

/// Derives `sea_orm_paradedb::search_result::ParadeDbSearchResult` for a named struct.
///
/// Mark projection fields with one of:
///
/// - `#[paradedb(score)]`
/// - `#[paradedb(explain_score)]`
/// - `#[paradedb(snippet)]`
/// - `#[paradedb(snippets)]`
/// - `#[paradedb(snippet_positions)]`
/// - `#[paradedb(distance)]`
///
/// The generated aliases are the Rust field names. Use
/// `ParadeDbSelectExt::pdb_project` to select those aliases automatically.
///
/// This crate cannot depend on `sea-orm-paradedb`, so the compiling example lives
/// on [`sea_orm_paradedb::search_result`](https://docs.rs/sea-orm-paradedb/latest/sea_orm_paradedb/search_result/).
/// Enable the parent crate with the `macros` feature:
///
/// ```ignore
/// use sea_orm::FromQueryResult;
/// use sea_orm_paradedb::ParadeDbSearchResult;
///
/// #[derive(Clone, Debug, FromQueryResult, ParadeDbSearchResult)]
/// struct ItemHit {
///     id: i32,
///     description: String,
///     #[paradedb(score)]
///     score: f32,
///     #[paradedb(snippet)]
///     snippet: Option<String>,
/// }
/// ```
#[proc_macro_derive(ParadeDbSearchResult, attributes(paradedb))]
pub fn derive_paradedb_search_result(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    match expand(input) {
        Ok(tokens) => tokens.into(),
        Err(err) => err.to_compile_error().into(),
    }
}

fn expand(input: DeriveInput) -> syn::Result<proc_macro2::TokenStream> {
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
                } else {
                    return Err(meta.error(
                        "unknown paradedb attribute; expected score, explain_score, snippet, snippets, snippet_positions, or distance",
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

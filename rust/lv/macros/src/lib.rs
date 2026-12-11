//! Template macros for `lv`, which re-exports them.

#![warn(missing_docs)]

mod event;
mod file;
mod inline;
mod template;

use std::{env, fs, path::Path};

use proc_macro2::TokenStream;
use quote::quote;
use syn::{DeriveInput, LitStr, parse_macro_input};

/// Turns inline markup into an `lv::Rendered`.
///
/// Text is quoted, and `{expression}` inserts a value:
///
/// ```ignore
/// html! { <p class="total">"Count is " {count}</p> }
/// ```
#[proc_macro]
pub fn html(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    inline::parse(input.into())
        .map(|nodes| template::expand(&nodes))
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Turns an HTML file into an `lv::Rendered`.
///
/// The path is relative to the crate's `Cargo.toml`. Text is ordinary HTML, and
/// `{expression}` can use any variable in scope where the macro is called:
///
/// ```ignore
/// fn layout(title: &str, content: Rendered) -> Rendered {
///     html_file!("layouts/app.html")
/// }
/// ```
#[proc_macro]
pub fn html_file(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let path = parse_macro_input!(input as LitStr);
    expand_file(&path)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Implements `lv::Event` and `lv::EventBinding` for an enum of events.
///
/// Variant names become snake_case event names. A unit variant or one with named fields
/// takes its fields from the event's JSON value. `#[event(form)]` marks a variant whose
/// single field is decoded from form data, and `#[event(nested)]` one that passes on the
/// events of a feature, named with its prefix. Each of these two kinds also gets a
/// constant for templates, such as `TodoEvent::SAVE`.
///
/// ```ignore
/// #[derive(Event)]
/// enum TodoEvent {
///     Toggle { id: u64 },
///     #[event(form)]
///     Save(TodoForm),
///     #[event(nested)]
///     Comments(CommentEvent),
/// }
/// ```
#[proc_macro_derive(Event, attributes(event))]
pub fn derive_event(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    event::derive(&input)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

fn expand_file(literal: &LitStr) -> syn::Result<TokenStream> {
    let relative = literal.value();
    let error = |message: String| syn::Error::new(literal.span(), message);
    let crate_root = env::var("CARGO_MANIFEST_DIR")
        .map_err(|source| error(format!("cannot read CARGO_MANIFEST_DIR: {source}")))?;
    let path = Path::new(&crate_root).join(&relative);
    let source = fs::read_to_string(&path)
        .map_err(|source| error(format!("cannot read {}: {source}", path.display())))?;
    let nodes = file::parse(&source).map_err(|source| error(format!("{relative}:{source}")))?;
    let template = template::expand(&nodes);
    let absolute = path
        .to_str()
        .ok_or_else(|| error(format!("{} is not valid UTF-8", path.display())))?;
    Ok(quote! {{
        // Makes cargo rebuild when the file changes.
        const _: &str = ::core::include_str!(#absolute);
        #template
    }})
}

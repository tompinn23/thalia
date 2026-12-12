//! `#[derive(Event)]`: decoding and template bindings for an enum of events.

use std::collections::HashSet;

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, Ident, Type, Variant, Visibility};

/// How a variant gets its value.
enum Kind {
    /// From JSON fields, or nothing for a unit variant.
    Payload(Vec<(Ident, Type)>),
    Form(Type),
    Nested(Type),
}

struct EventVariant {
    ident: Ident,
    /// The name on the wire, in snake_case.
    name: String,
    kind: Kind,
}

pub fn derive(input: &DeriveInput) -> syn::Result<TokenStream> {
    let Data::Enum(data) = &input.data else {
        return Err(syn::Error::new_spanned(
            &input.ident,
            "`Event` can only be derived for an enum",
        ));
    };
    if !input.generics.params.is_empty() {
        return Err(syn::Error::new_spanned(
            &input.generics,
            "`Event` cannot be derived for a generic enum",
        ));
    }
    let variants = data
        .variants
        .iter()
        .map(event_variant)
        .collect::<syn::Result<Vec<_>>>()?;
    let mut names = HashSet::new();
    if let Some(duplicate) = variants.iter().find(|variant| !names.insert(&variant.name)) {
        return Err(syn::Error::new_spanned(
            &duplicate.ident,
            format!(
                "another variant also has the event name {:?}",
                duplicate.name
            ),
        ));
    }

    let ident = &input.ident;
    let visibility = &input.vis;
    let nested = variants.iter().filter_map(decode_nested);
    let decoders = variants.iter().filter_map(decode_arm);
    let bindings = variants.iter().map(binding_arm);
    let constants: Vec<_> = variants
        .iter()
        .filter_map(|variant| constant(variant, visibility))
        .collect();
    let constants = (!constants.is_empty()).then(|| {
        quote! {
            impl #ident {
                #(#constants)*
            }
        }
    });
    Ok(quote! {
        impl ::lv::Event for #ident {
            fn decode(
                name: &str,
                value: ::lv::EventValue<'_>,
            ) -> ::core::result::Result<Self, ::lv::EventError> {
                #(#nested)*
                match name {
                    #(#decoders)*
                    _ => ::core::result::Result::Err(::lv::EventError::Unknown {
                        name: ::std::borrow::ToOwned::to_owned(name),
                    }),
                }
            }
        }

        impl ::lv::EventBinding for #ident {
            fn binding(&self) -> ::lv::Binding {
                match self {
                    #(#bindings)*
                }
            }
        }

        #constants
    })
}

fn event_variant(variant: &Variant) -> syn::Result<EventVariant> {
    let marker = variant_marker(variant)?;
    let only_field = || match &variant.fields {
        Fields::Unnamed(fields) if fields.unnamed.len() == 1 => Ok(fields.unnamed[0].ty.clone()),
        _ => Err(syn::Error::new_spanned(
            variant,
            "this variant needs exactly one unnamed field, such as `Save(TodoForm)`",
        )),
    };
    let kind = match marker.as_deref() {
        Some("form") => Kind::Form(only_field()?),
        Some("nested") => Kind::Nested(only_field()?),
        _ => Kind::Payload(match &variant.fields {
            Fields::Unit => Vec::new(),
            Fields::Named(fields) => fields
                .named
                .iter()
                .map(|field| {
                    let ident = field.ident.clone().expect("named fields have names");
                    (ident, field.ty.clone())
                })
                .collect(),
            Fields::Unnamed(_) => {
                return Err(syn::Error::new_spanned(
                    variant,
                    "give the fields names, or mark the variant `#[event(form)]` or `#[event(nested)]`",
                ));
            }
        }),
    };
    Ok(EventVariant {
        ident: variant.ident.clone(),
        name: snake_case(&variant.ident.to_string()),
        kind,
    })
}

/// Reads `#[event(form)]` or `#[event(nested)]`.
fn variant_marker(variant: &Variant) -> syn::Result<Option<String>> {
    let mut markers = variant
        .attrs
        .iter()
        .filter(|attribute| attribute.path().is_ident("event"))
        .map(|attribute| {
            let marker: Ident = attribute.parse_args()?;
            match marker.to_string().as_str() {
                "form" | "nested" => Ok(marker.to_string()),
                _ => Err(syn::Error::new_spanned(
                    marker,
                    "expected `#[event(form)]` or `#[event(nested)]`",
                )),
            }
        });
    let first = markers.next().transpose()?;
    match markers.next() {
        Some(_) => Err(syn::Error::new_spanned(
            variant,
            "a variant can have only one `#[event(...)]` attribute",
        )),
        None => Ok(first),
    }
}

fn decode_nested(variant: &EventVariant) -> Option<TokenStream> {
    let Kind::Nested(ty) = &variant.kind else {
        return None;
    };
    let ident = &variant.ident;
    let prefix = format!("{}.", variant.name);
    Some(quote! {
        if let ::core::option::Option::Some(rest) = name.strip_prefix(#prefix) {
            return <#ty as ::lv::Event>::decode(rest, value).map(Self::#ident);
        }
    })
}

fn decode_arm(variant: &EventVariant) -> Option<TokenStream> {
    let ident = &variant.ident;
    let name = &variant.name;
    let body = match &variant.kind {
        Kind::Nested(_) => return None,
        Kind::Form(ty) => quote! {
            ::lv::macro_support::decode_form::<#ty>(name, value).map(Self::#ident)
        },
        Kind::Payload(fields) if fields.is_empty() => quote! {
            ::core::result::Result::Ok(Self::#ident {})
        },
        Kind::Payload(fields) => {
            let (names, types): (Vec<_>, Vec<_>) = fields.iter().cloned().unzip();
            quote! {{
                #[derive(::lv::macro_support::serde::Deserialize)]
                #[serde(crate = "::lv::macro_support::serde")]
                struct Fields {
                    #(#names: #types),*
                }
                let fields: Fields = ::lv::macro_support::decode_payload(name, value)?;
                ::core::result::Result::Ok(Self::#ident { #(#names: fields.#names),* })
            }}
        }
    };
    Some(quote!(#name => #body,))
}

fn binding_arm(variant: &EventVariant) -> TokenStream {
    let ident = &variant.ident;
    let name = &variant.name;
    match &variant.kind {
        Kind::Form(_) => quote! {
            Self::#ident(_) => ::lv::macro_support::name_binding(#name),
        },
        Kind::Nested(_) => quote! {
            Self::#ident(inner) => ::lv::macro_support::nested_binding(
                #name,
                ::lv::EventBinding::binding(inner),
            ),
        },
        Kind::Payload(fields) if fields.is_empty() => quote! {
            Self::#ident { .. } => ::lv::macro_support::name_binding(#name),
        },
        Kind::Payload(fields) => {
            let (names, types): (Vec<_>, Vec<_>) = fields.iter().cloned().unzip();
            quote! {
                Self::#ident { #(#names),* } => {
                    #[derive(::lv::macro_support::serde::Serialize)]
                    #[serde(crate = "::lv::macro_support::serde")]
                    struct Fields<'a> {
                        #(#names: &'a #types),*
                    }
                    ::lv::macro_support::payload_binding(#name, &Fields { #(#names),* })
                }
            }
        }
    }
}

fn constant(variant: &EventVariant, visibility: &Visibility) -> Option<TokenStream> {
    let ident = format_ident!("{}", variant.name.to_uppercase(), span = Span::call_site());
    let name = &variant.name;
    match &variant.kind {
        Kind::Payload(_) => None,
        Kind::Form(_) => Some(quote! {
            #visibility const #ident: ::lv::FormEvent = ::lv::macro_support::form_event(#name);
        }),
        Kind::Nested(_) => Some(quote! {
            #visibility const #ident: ::lv::Scope = ::lv::macro_support::scope(#name);
        }),
    }
}

/// `MoveUp` becomes `move_up`.
fn snake_case(name: &str) -> String {
    name.chars()
        .enumerate()
        .flat_map(|(index, character)| {
            let separator = (index > 0 && character.is_uppercase()).then_some('_');
            separator.into_iter().chain(character.to_lowercase())
        })
        .collect()
}

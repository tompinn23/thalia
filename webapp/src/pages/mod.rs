//! The pages, one a module.

pub mod account;
pub mod admin;
pub mod home;
pub mod library;
pub mod lists;
pub mod movie;
pub mod play;
pub mod search;
pub mod show;
pub mod watch;

use leptos::prelude::*;
use leptos_router::hooks::use_params_map;

use crate::api::{ApiError, ApiResult};
use crate::components::{Loading, Notice};
use crate::place::keep_place;

/// The positive `:id` of the page's path; None when it's something else.
fn use_id() -> Memo<Option<i64>> {
    let params = use_params_map();
    Memo::new(move |_| {
        params
            .with(|params| params.get("id"))
            .and_then(|id| id.parse().ok())
            .filter(|id| *id > 0)
    })
}

/// A page whose data didn't come: `missing` when there is no such thing.
fn failed(error: &ApiError, missing: &'static str) -> AnyView {
    if error.is_not_found() {
        return view! { <Notice id="not-found" title=missing /> }.into_any();
    }
    let reason = error.to_string();
    view! {
        <Notice id="page-error" title="Could not load this page">
            <p>{reason}</p>
        </Notice>
    }
    .into_any()
}

/// A page about the thing with the id in its path: `view` of it, or `missing` when the id is none.
fn page_of(missing: &'static str, view: impl Fn(i64) -> AnyView + Send + 'static) -> impl IntoView {
    let id = use_id();
    move || match id.get() {
        Some(id) => view(id),
        None => view! { <Notice id="not-found" title=missing /> }.into_any(),
    }
}

/// `view` of what `data` holds, once it's there; `missing` when the server knows no such thing.
/// Going back to the page at `path` finds it scrolled as it was.
fn loaded<T: Clone + 'static>(
    path: String,
    data: LocalResource<ApiResult<T>>,
    missing: &'static str,
    view: impl Fn(T) -> AnyView + Send + 'static,
) -> impl IntoView {
    let ready = Signal::derive(move || data.with(Option::is_some));
    keep_place(path, ready, Signal::stored(0));
    move || match data.get() {
        None => view! { <Loading /> }.into_any(),
        Some(Err(error)) => failed(&error, missing),
        Some(Ok(data)) => view(data),
    }
}

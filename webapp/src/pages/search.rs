//! Search results. The query is in the URL (`/search?q=…`): typing changes it, and the page
//! searches for what's there, so results can be shared and Back works.

use std::time::Duration;

use leptos::ev;
use leptos::html::Input;
use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::NavigateOptions;
use leptos_router::hooks::{use_navigate, use_query_map};

use crate::api::{self, ItemPage};
use crate::components::{FIELD_CLASS, PageHeader};
use crate::format::pluralize;
use crate::media::PosterGrid;
use crate::pages::loaded;

const LIMIT: usize = 120;
const TYPING: Duration = Duration::from_millis(250);

/// The results' route for a query, as `navigate` takes it: without the base.
pub fn search_route(query: &str) -> String {
    format!(
        "/search?q={}",
        String::from(js_sys::encode_uri_component(query.trim()))
    )
}

#[component]
pub fn SearchPage() -> impl IntoView {
    let params = use_query_map();
    let query = Memo::new(move |_| {
        params
            .with(|params| params.get("q"))
            .unwrap_or_default()
            .trim()
            .to_string()
    });
    let found = LocalResource::new(move || {
        let query = query.get();
        async move {
            let page = if query.is_empty() {
                ItemPage {
                    items: vec![],
                    total: 0,
                }
            } else {
                api::search(&query, LIMIT).await?
            };
            Ok((query, page))
        }
    });

    let input = NodeRef::<Input>::new();
    input.on_load(|input| {
        // An input that's in the page can take the focus.
        let _ = input.focus();
    });
    // The search in the top bar changes the query too; what's being typed here stays.
    Effect::new(move |_| {
        let query = query.get();
        if let Some(input) = input.get()
            && input.value().trim() != query
            && document().active_element().as_ref() != Some(input.as_ref())
        {
            input.set_value(&query);
        }
    });
    let navigate = use_navigate();
    let search = move |value: String| {
        let options = NavigateOptions {
            replace: true,
            scroll: false,
            ..Default::default()
        };
        navigate(&search_route(&value), options);
    };
    let mut typed = debounce(TYPING, search.clone());

    let title = move || match query.get() {
        query if query.is_empty() => "Search".to_string(),
        query => format!("{query} · Search"),
    };
    let results = loaded(
        "/search".to_string(),
        found,
        "No results",
        |(query, page)| {
            let summary = if query.is_empty() {
                String::new()
            } else if page.total == 0 {
                format!("Nothing matches “{query}”.")
            } else {
                let count = pluralize(page.total as i64, "result");
                format!("{count} for “{query}”")
            };
            view! {
                <p id="search-summary" class="-mt-3 mb-6 px-[clamp(16px,4vw,48px)] text-sm text-muted">
                    {summary}
                </p>
                <PosterGrid id="search-results" items=page.items />
            }
            .into_any()
        },
    );
    view! {
        <Title text=title />
        <PageHeader title="Search">
            <form
                id="search-form"
                class="w-full max-w-md"
                on:submit=move |event: ev::SubmitEvent| {
                    event.prevent_default();
                    search(input.get_untracked().expect("the form has its input").value());
                }
            >
                <input
                    node_ref=input
                    type="search"
                    id="search-q"
                    name="q"
                    value=query.get_untracked()
                    placeholder="Title"
                    aria-label="Title"
                    autocomplete="off"
                    class=FIELD_CLASS
                    on:input=move |event| typed(event_target_value(&event))
                />
            </form>
        </PageHeader>
        {results}
    }
}

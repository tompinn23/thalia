//! Every show and movie in a library by title, loading more as you scroll.

use std::collections::{HashMap, HashSet};

use leptos::html::Div;
use leptos::prelude::*;
use leptos_meta::Title;
use send_wrapper::SendWrapper;
use wasm_bindgen::prelude::*;
use web_sys::{IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit};

use crate::api::{self, ApiError, Item, Library};
use crate::changes::use_changes;
use crate::components::{Empty, Loading, Notice, PageHeader, Size, Variant, button_class};
use crate::format::{library_path, pluralize};
use crate::media::{GRID_CLASS, PosterCard};
use crate::pages::{failed, page_of};
use crate::place::keep_place;

const PAGE_SIZE: usize = 60;
/// How far below the screen the end of the grid is when the next page is asked for.
const AHEAD: &str = "800px";
const MISSING: &str = "No such library";

#[component]
pub fn LibraryPage() -> impl IntoView {
    page_of(MISSING, |id| {
        let library = LocalResource::new(move || api::library(id));
        (move || match library.get() {
            None => view! { <Loading /> }.into_any(),
            Some(Err(error)) => failed(&error, MISSING),
            Some(Ok(library)) => view! { <Grid library /> }.into_any(),
        })
        .into_any()
    })
}

#[component]
fn Grid(library: Library) -> impl IntoView {
    let Library { id, name, .. } = library;
    let items = RwSignal::new(Vec::<(i64, ArcRwSignal<Item>)>::new());
    let total = RwSignal::new(None::<usize>);
    let error = RwSignal::new(None::<ApiError>);

    // Back from a movie, the page shows as much as it did.
    let shown_before = keep_place(
        library_path(id),
        Signal::derive(move || total.get().is_some()),
        Signal::derive(move || items.with(Vec::len)),
    );
    let first_page = shown_before.unwrap_or(0).max(PAGE_SIZE);

    let load = Action::new_local(move |count: &usize| {
        let count = *count;
        let offset = items.with_untracked(Vec::len);
        async move {
            match api::library_items(id, offset, count).await {
                Ok(page) => {
                    error.set(None);
                    // A short page means the library shrank since it was counted: that's all.
                    let short = page.items.len() < count;
                    items.update(|items| {
                        // Items added since the first page can push one shown already into
                        // this one.
                        let seen: HashSet<i64> = items.iter().map(|(id, _)| *id).collect();
                        items.extend(
                            page.items
                                .into_iter()
                                .filter(|item| !seen.contains(&item.id))
                                .map(|item| (item.id, ArcRwSignal::new(item))),
                        );
                    });
                    total.set(Some(if short {
                        items.with_untracked(Vec::len)
                    } else {
                        page.total
                    }));
                }
                Err(e) => error.set(Some(e)),
            }
        }
    });
    load.dispatch(first_page);
    let next_page = move || {
        let empty = items.with_untracked(Vec::is_empty);
        load.dispatch(if empty { first_page } else { PAGE_SIZE });
    };

    // Each page loaded moves the end of the grid, which is then watched anew: if it's still
    // near the screen, the next page follows.
    let end = NodeRef::<Div>::new();
    Effect::new(move |_| {
        let shown = items.with(Vec::len);
        let more = total.get().is_some_and(|total| shown < total);
        if let (true, Some(end)) = (more, end.get()) {
            on_approach(&end, move || {
                if !load.pending().get_untracked() {
                    next_page();
                }
            });
        }
    });

    // Reads the items shown again, for their progress.
    let refresh = Action::new_local(move |(): &()| {
        let shown = items.get_untracked();
        async move {
            match api::library_items(id, 0, shown.len()).await {
                Ok(page) => {
                    let mut fresh: HashMap<i64, Item> =
                        page.items.into_iter().map(|item| (item.id, item)).collect();
                    for (id, item) in shown {
                        if let Some(fresh) = fresh.remove(&id) {
                            item.set(fresh);
                        }
                    }
                }
                Err(e) => error.set(Some(e)),
            }
        }
    });
    let progress = use_changes().progress;
    let stale = RwSignal::new(false);
    Effect::new(move |before: Option<()>| {
        progress.track();
        if before.is_some() {
            stale.set(true);
        }
    });
    Effect::new(move |_| {
        // What's on its way may have been read before the change, so after it.
        if stale.get() && !load.pending().get() && items.with(|items| !items.is_empty()) {
            stale.set(false);
            refresh.dispatch(());
        }
    });

    let count = Signal::derive(move || {
        total
            .get()
            .map(|total| pluralize(total as i64, "title"))
            .unwrap_or_default()
    });
    let empty = move || {
        (total.get() == Some(0))
            .then(|| view! { <Empty id="library-empty" text="Nothing scanned yet." /> })
    };
    let failure = move || {
        error.get().map(|error| {
            view! {
                <Notice id="load-error" title="Could not load the titles">
                    <p>{error.to_string()}</p>
                    <button
                        type="button"
                        id="load-again"
                        class=button_class(Variant::Ghost, Size::Md)
                        on:click=move |_| next_page()
                    >
                        "Try again"
                    </button>
                </Notice>
            }
        })
    };
    view! {
        <Title text=name.clone() />
        <PageHeader title=name meta=count />
        {empty}
        <ul id="library-items" class=GRID_CLASS>
            <For each=move || items.get() key=|(id, _)| *id let((id, item))>
                <li id=format!("items-{id}")>
                    <PosterCard section="items" item />
                </li>
            </For>
        </ul>
        <div node_ref=end></div>
        <Show when=move || load.pending().get()>
            <Loading />
        </Show>
        {failure}
    }
}

/// Runs `then` when `element` comes near the screen, or right away if it's there, until the
/// surrounding effect runs again or goes away.
fn on_approach(element: &web_sys::Element, then: impl Fn() + 'static) {
    let callback = Closure::<dyn Fn(Vec<IntersectionObserverEntry>)>::new(
        move |entries: Vec<IntersectionObserverEntry>| {
            if entries.iter().any(|entry| entry.is_intersecting()) {
                then();
            }
        },
    );
    let options = IntersectionObserverInit::new();
    options.set_root_margin(AHEAD);
    let observer =
        IntersectionObserver::new_with_options(callback.as_ref().unchecked_ref(), &options)
            .expect("the root margin is valid");
    observer.observe(element);
    let watching = SendWrapper::new((observer, callback));
    on_cleanup(move || watching.0.disconnect());
}

//! The menus on cards and pages, and what they do to an item.

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;

use crate::api::{self, Item, ItemList, ItemType};
use crate::changes::use_changes;
use crate::components::{Icon, Size, Variant, button_class};
use crate::flash::use_flash;

/// How a menu looks and where it opens from.
#[derive(Clone, Copy)]
pub enum MenuKind {
    /// Over a card's corner, shown on hover, on focus and on touch screens. Its list stays
    /// inside the card.
    Card,
    /// A bordered button beside a page's other actions.
    Page,
    /// The same, smaller: beside an episode or a season.
    Row,
}

/// A button opening a list of [`MenuEntry`]s. A click anywhere closes it.
#[component]
pub fn Menu(
    #[prop(into)] id: String,
    label: String,
    kind: MenuKind,
    children: ChildrenFn,
) -> impl IntoView {
    let (place, button, icon, width) = match kind {
        MenuKind::Card => (
            "absolute top-1.5 right-1.5",
            "grid size-8 cursor-pointer place-items-center bg-black/70 text-ink opacity-0 transition hover:text-accent group-hover:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100",
            "hero-bars-3",
            "w-max",
        ),
        MenuKind::Page => (
            "relative",
            "grid size-10 cursor-pointer place-items-center border border-line text-muted transition hover:border-accent hover:text-ink",
            "hero-ellipsis-horizontal",
            "min-w-56",
        ),
        MenuKind::Row => (
            "relative",
            "grid size-8 cursor-pointer place-items-center border border-line text-muted transition hover:border-accent hover:text-ink",
            "hero-ellipsis-horizontal",
            "min-w-56",
        ),
    };
    let menu_id = format!("{id}-menu");
    let open = RwSignal::new(false);
    let root = NodeRef::<leptos::html::Div>::new();
    let clicks = window_event_listener(ev::click, move |event| {
        let target = event
            .target()
            .and_then(|target| target.dyn_into::<web_sys::Node>().ok());
        let inside = root
            .get_untracked()
            .is_some_and(|root| root.contains(target.as_ref()));
        if !inside && open.get_untracked() {
            open.set(false);
        }
    });
    on_cleanup(move || clicks.remove());
    view! {
        <div id=id class=place node_ref=root>
            <button
                type="button"
                aria-label=label
                aria-haspopup="menu"
                aria-expanded=move || open.get().to_string()
                class=button
                on:click=move |_| open.update(|open| *open = !*open)
            >
                <Icon name=icon class="size-5" />
            </button>
            <Show when=move || open.get()>
                <ul
                    id=menu_id.clone()
                    role="menu"
                    class=format!(
                        "absolute right-0 z-30 mt-1 border border-line bg-surface-2 py-1 shadow-xl shadow-black/50 {width}",
                    )
                    on:click=move |_| open.set(false)
                >
                    {children()}
                </ul>
            </Show>
        </div>
    }
}

#[component]
fn MenuEntry(label: Signal<String>, on_click: Callback<()>) -> impl IntoView {
    view! {
        <li role="none">
            <button
                type="button"
                role="menuitem"
                class="block w-full cursor-pointer px-4 py-2 text-left text-sm transition hover:bg-line"
                on:click=move |_| on_click.run(())
            >
                {label}
            </button>
        </li>
    }
}

/// Marks the item as watched, or as unwatched when it is.
#[component]
pub fn WatchedEntry(item: RwSignal<Item>) -> impl IntoView {
    let flash = use_flash();
    let edits = use_changes().edits;
    let label = Signal::derive(move || {
        item.with(|item| {
            let noun = match item.item_type {
                ItemType::Show => " show",
                ItemType::Season => " season",
                ItemType::Movie | ItemType::Episode => "",
            };
            let state = if item.watch.played {
                "unwatched"
            } else {
                "watched"
            };
            format!("Mark{noun} as {state}")
        })
    });
    let toggle = move |()| {
        let (id, watched) = item.with_untracked(|item| (item.id, !item.watch.played));
        spawn_local(async move {
            match api::set_watched(id, watched).await {
                Ok(changed) => {
                    // The page may be gone by now.
                    item.try_set(changed);
                    edits.notify();
                    flash.info(if watched {
                        "Marked as watched."
                    } else {
                        "Marked as unwatched."
                    });
                }
                Err(error) => flash.error(&error),
            }
        });
    };
    view! { <MenuEntry label on_click=Callback::new(toggle) /> }
}

/// Puts a movie or show on the watchlist, or takes it off.
fn use_watchlist(item: RwSignal<Item>) -> Action<(), ()> {
    let flash = use_flash();
    let edits = use_changes().edits;
    Action::new_local(move |(): &()| {
        let (id, listed) = item.with_untracked(|item| (item.id, !item.watchlisted));
        async move {
            match api::set_watchlisted(id, listed).await {
                Ok(()) => {
                    // The page may be gone by now.
                    item.try_update(|item| item.watchlisted = listed);
                    edits.notify();
                    flash.info(if listed {
                        "Added to your watchlist."
                    } else {
                        "Removed from your watchlist."
                    });
                }
                Err(error) => flash.error(&error),
            }
        }
    })
}

#[component]
pub fn WatchlistEntry(item: RwSignal<Item>) -> impl IntoView {
    let toggle = use_watchlist(item);
    let label = Signal::derive(move || {
        if item.with(|item| item.watchlisted) {
            "Remove from watchlist".to_string()
        } else {
            "Add to watchlist".to_string()
        }
    });
    let on_click = Callback::new(move |()| {
        toggle.dispatch(());
    });
    view! { <MenuEntry label on_click /> }
}

/// The watchlist as a page's button; filled while the item is on it.
#[component]
pub fn WatchlistButton(item: RwSignal<Item>) -> impl IntoView {
    let toggle = use_watchlist(item);
    let listed = Memo::new(move |_| item.with(|item| item.watchlisted));
    let icon = move || {
        if listed.get() {
            view! { <Icon name="hero-bookmark-solid" class="size-4" /> }
        } else {
            view! { <Icon name="hero-bookmark" class="size-4" /> }
        }
    };
    view! {
        <button
            id="watchlist"
            type="button"
            aria-pressed=move || listed.get().to_string()
            disabled=toggle.pending()
            class=button_class(Variant::Ghost, Size::Md)
            on:click=move |_| {
                toggle.dispatch(());
            }
        >
            {icon}
            " Watchlist"
        </button>
    }
}

/// Adds a movie or episode to one of the playlists.
#[component]
pub fn PlaylistEntries(item_id: i64, playlists: Vec<ItemList>) -> impl IntoView {
    let flash = use_flash();
    playlists
        .into_iter()
        .map(|ItemList { id, name, .. }| {
            let add = move |()| {
                spawn_local(async move {
                    match api::add_to_playlist(id, item_id).await {
                        Ok(()) => flash.info("Added to the playlist."),
                        Err(error) => flash.error(&error),
                    }
                });
            };
            let label = Signal::stored(format!("Add to {name}"));
            view! { <MenuEntry label on_click=Callback::new(add) /> }
        })
        .collect_view()
}

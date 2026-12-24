//! `/collections` and `/playlists`, and one of either: play it, rename it, delete it, and (for
//! lists made by hand) remove or reorder what's in it.

use futures::try_join;
use leptos::ev;
use leptos::html::{Input, Textarea};
use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::hooks::use_navigate;

use crate::api::{self, ApiResult, Item, ItemList, ListDetails, ListKind, ListSource, Role};
use crate::changes::use_changes;
use crate::components::{
    Empty, FIELD_CLASS, Icon, LABEL_CLASS, PageHeader, Size, Variant, button_class, confirm,
};
use crate::flash::use_flash;
use crate::format::{play_path, pluralize};
use crate::media::{GRID_CLASS, PosterCard};
use crate::pages::{loaded, page_of};
use crate::shell::use_me;

const NAME_LENGTH: &str = "200";

/// As `navigate` takes it: without the base.
fn root(kind: ListKind) -> &'static str {
    match kind {
        ListKind::Collection => "/collections",
        ListKind::Playlist => "/playlists",
    }
}

fn plural_title(kind: ListKind) -> &'static str {
    match kind {
        ListKind::Collection => "Collections",
        ListKind::Playlist => "Playlists",
    }
}

fn missing(kind: ListKind) -> &'static str {
    match kind {
        ListKind::Collection => "No such collection",
        ListKind::Playlist => "No such playlist",
    }
}

/// Anyone makes playlists; collections are curated by admins.
fn use_can_edit(kind: ListKind) -> Signal<bool> {
    let me = use_me();
    Signal::derive(move || {
        kind == ListKind::Playlist || me.get().is_some_and(|me| me.role == Role::Admin)
    })
}

#[component]
pub fn CollectionsPage() -> impl IntoView {
    view! { <Index kind=ListKind::Collection /> }
}

#[component]
pub fn PlaylistsPage() -> impl IntoView {
    view! { <Index kind=ListKind::Playlist /> }
}

#[component]
pub fn CollectionPage() -> impl IntoView {
    list_page(ListKind::Collection)
}

#[component]
pub fn PlaylistPage() -> impl IntoView {
    list_page(ListKind::Playlist)
}

#[component]
fn Index(kind: ListKind) -> impl IntoView {
    let lists = LocalResource::new(move || api::lists(kind));
    let can_edit = use_can_edit(kind);
    let form = move || {
        can_edit
            .get()
            .then(|| view! { <NewList kind on_created=Callback::new(move |()| lists.refetch()) /> })
    };
    let path = root(kind).to_string();
    let cards = loaded(path, lists, "No lists", move |lists| {
        if lists.is_empty() {
            return view! { <Empty id="no-lists" text=format!("No {}s yet.", kind.word()) /> }
                .into_any();
        }
        view! {
            <ul id="lists" class=GRID_CLASS>
                {lists
                    .into_iter()
                    .map(|list| {
                        let id = list.id;
                        view! {
                            <li id=format!("lists-{id}")>
                                <ListCard kind list />
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        }
        .into_any()
    });
    view! {
        <Title text=plural_title(kind) />
        <PageHeader title=plural_title(kind)>{form}</PageHeader>
        {cards}
    }
}

#[component]
fn NewList(kind: ListKind, on_created: Callback<()>) -> impl IntoView {
    let flash = use_flash();
    let input = NodeRef::<Input>::new();
    let create = Action::new_local(move |name: &String| {
        let details = ListDetails {
            name: name.clone(),
            overview: None,
        };
        async move {
            match api::create_list(kind, &details).await {
                Ok(()) => {
                    if let Some(input) = input.try_get_untracked().flatten() {
                        input.set_value("");
                    }
                    on_created.run(());
                }
                Err(error) => flash.error(&error),
            }
        }
    });
    view! {
        <form
            id="new-list-form"
            class="flex items-start gap-2"
            on:submit=move |event: ev::SubmitEvent| {
                event.prevent_default();
                create.dispatch(input.get_untracked().expect("the form has its input").value());
            }
        >
            <input
                node_ref=input
                id="list-name"
                name="name"
                placeholder=format!("New {}", kind.word())
                aria-label="Name"
                maxlength=NAME_LENGTH
                required
                class=FIELD_CLASS
            />
            <button class=button_class(Variant::Primary, Size::Md) disabled=create.pending()>
                "Create"
            </button>
        </form>
    }
}

/// Up to four covers, the list's name and its size.
#[component]
fn ListCard(kind: ListKind, list: ItemList) -> impl IntoView {
    let covers = (0..4)
        .map(|slot| match list.cover_item_ids.get(slot) {
            Some(id) => view! {
                <img
                    src=format!("/media/items/{id}/images/poster?width=160")
                    alt=""
                    loading="lazy"
                    class="size-full bg-surface-2 object-cover"
                />
            }
            .into_any(),
            None => view! { <span class="bg-surface-2"></span> }.into_any(),
        })
        .collect_view();
    view! {
        <article class="group relative w-40">
            <div class="grid aspect-square grid-cols-2 gap-px overflow-hidden bg-line transition group-hover:ring-2 group-hover:ring-accent/70">
                {covers}
            </div>
            <h3 class="mt-2 truncate text-sm font-semibold">
                <a
                    href=format!("{}/{}", root(kind), list.id)
                    class="after:absolute after:inset-0 hover:text-accent"
                >
                    {list.name.clone()}
                </a>
            </h3>
            <p class="text-xs text-muted">{size(&list)}</p>
        </article>
    }
}

fn size(list: &ItemList) -> String {
    let count = pluralize(list.item_count, "item");
    match list.source {
        ListSource::Manual => count,
        ListSource::Tmdb => format!("{count} · TMDB"),
    }
}

async fn load(kind: ListKind, id: i64) -> ApiResult<(ItemList, Vec<Item>)> {
    try_join!(api::list(kind, id), api::list_items(kind, id))
}

fn list_page(kind: ListKind) -> impl IntoView {
    page_of(missing(kind), move |id| {
        let progress = use_changes().progress;
        let list = LocalResource::new(move || {
            progress.track();
            load(kind, id)
        });
        let editing = RwSignal::new(false);
        let changed = Callback::new(move |()| list.refetch());
        let path = format!("{}/{id}", root(kind));
        loaded(path, list, missing(kind), move |(list, items)| {
            view! { <List kind list items editing changed /> }.into_any()
        })
        .into_any()
    })
}

/// The ids with the one `by` places from `index` swapped with it, if there is one there.
fn swapped(items: &[Item], index: usize, by: isize) -> Option<Vec<i64>> {
    let mut ids: Vec<i64> = items.iter().map(|item| item.id).collect();
    let to = index.checked_add_signed(by).filter(|to| *to < ids.len())?;
    ids.swap(index, to);
    Some(ids)
}

/// One change to the list, after which it's read again.
enum Change {
    Remove(i64),
    Order(Vec<i64>),
}

#[component]
fn List(
    kind: ListKind,
    list: ItemList,
    items: Vec<Item>,
    editing: RwSignal<bool>,
    changed: Callback<()>,
) -> impl IntoView {
    let flash = use_flash();
    let navigate = use_navigate();
    let can_edit = use_can_edit(kind);
    let id = list.id;
    let by_hand = list.source == ListSource::Manual;

    let change = Action::new_local(move |change: &Change| {
        let change = match change {
            Change::Remove(item) => Change::Remove(*item),
            Change::Order(ids) => Change::Order(ids.clone()),
        };
        async move {
            let done = match change {
                Change::Remove(item) => api::remove_from_list(kind, id, item).await,
                Change::Order(ids) => api::order_playlist(id, ids).await,
            };
            match done {
                Ok(()) => changed.run(()),
                Err(error) => flash.error(&error),
            }
        }
    });
    let delete = Action::new_local(move |(): &()| {
        let navigate = navigate.clone();
        async move {
            match api::delete_list(kind, id).await {
                Ok(()) => navigate(root(kind), Default::default()),
                Err(error) => flash.error(&error),
            }
        }
    });
    let confirm_delete = move |_| {
        if confirm(&format!("Delete this {}?", kind.word())) {
            delete.dispatch(());
        }
    };

    let play = items.iter().find_map(play_path).map(|to| {
        view! {
            <a id="play-list" href=to class=button_class(Variant::Primary, Size::Md)>
                <Icon name="hero-play-solid" class="size-4" />
                " Play"
            </a>
        }
    });
    let edit = move || {
        can_edit.get().then(|| {
            view! {
                <button
                    id="edit-list"
                    type="button"
                    class=button_class(Variant::Ghost, Size::Md)
                    on:click=move |_| editing.set(true)
                >
                    "Edit"
                </button>
                <button
                    id="delete-list"
                    type="button"
                    class=button_class(Variant::Danger, Size::Md)
                    disabled=delete.pending()
                    on:click=confirm_delete
                >
                    "Delete"
                </button>
            }
        })
    };
    let form = {
        let list = list.clone();
        move || {
            editing
                .get()
                .then(|| view! { <EditForm kind list=list.clone() editing changed /> })
        }
    };
    let overview = list.overview.clone().map(|text| {
        view! { <p class="-mt-2 mb-6 max-w-3xl px-[clamp(16px,4vw,48px)] text-ink/80">{text}</p> }
    });
    let none = items
        .is_empty()
        .then(|| view! { <Empty id="list-empty" text="Nothing in it yet." /> });

    let ghost = || button_class(Variant::Ghost, Size::Sm);
    let members = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let (item_id, title) = (item.id, item.title.clone());
            let step = |by: isize, label: &'static str, arrow: &'static str| {
                let order = swapped(&items, index, by);
                view! {
                    <button
                        type="button"
                        class=ghost()
                        aria-label=format!("Move {title} {label}")
                        disabled=order.is_none()
                        on:click=move |_| {
                            if let Some(ids) = order.clone() {
                                change.dispatch(Change::Order(ids));
                            }
                        }
                    >
                        {arrow}
                    </button>
                }
            };
            let moves = (kind == ListKind::Playlist)
                .then(|| (step(-1, "earlier", "←"), step(1, "later", "→")));
            let controls = view! {
                <div class="mt-2 flex gap-1" class:hidden=move || !(by_hand && can_edit.get())>
                    {moves}
                    <button
                        type="button"
                        class=ghost()
                        on:click=move |_| {
                            change.dispatch(Change::Remove(item_id));
                        }
                    >
                        "Remove"
                    </button>
                </div>
            };
            view! {
                <li id=format!("items-{item_id}")>
                    <PosterCard section="items" item=RwSignal::new(item.clone()) />
                    {controls}
                </li>
            }
        })
        .collect_view();
    view! {
        <Title text=list.name.clone() />
        <PageHeader title=list.name.clone() meta=size(&list)>
            {play}
            {edit}
        </PageHeader>
        {overview}
        {form}
        {none}
        <ul id="list-items" class=GRID_CLASS>
            {members}
        </ul>
    }
}

#[component]
fn EditForm(
    kind: ListKind,
    list: ItemList,
    editing: RwSignal<bool>,
    changed: Callback<()>,
) -> impl IntoView {
    let flash = use_flash();
    let name = NodeRef::<Input>::new();
    let overview = NodeRef::<Textarea>::new();
    let id = list.id;
    let save = Action::new_local(move |(): &()| {
        let details = ListDetails {
            name: name.get_untracked().expect("the form has a name").value(),
            overview: Some(
                overview
                    .get_untracked()
                    .expect("the form has a description")
                    .value(),
            ),
        };
        async move {
            match api::update_list(kind, id, &details).await {
                Ok(()) => {
                    editing.try_set(false);
                    changed.run(());
                }
                Err(error) => flash.error(&error),
            }
        }
    });
    view! {
        <form
            id="edit-list-form"
            class="mb-8 max-w-xl px-[clamp(16px,4vw,48px)]"
            on:submit=move |event: ev::SubmitEvent| {
                event.prevent_default();
                save.dispatch(());
            }
        >
            <label class="mb-3 block">
                <span class=LABEL_CLASS>"Name"</span>
                <input
                    node_ref=name
                    id="list-name"
                    name="name"
                    value=list.name
                    maxlength=NAME_LENGTH
                    required
                    class=FIELD_CLASS
                />
            </label>
            <label class="mb-3 block">
                <span class=LABEL_CLASS>"Description"</span>
                <textarea node_ref=overview id="list-overview" name="overview" rows="3" class=FIELD_CLASS>
                    {list.overview.unwrap_or_default()}
                </textarea>
            </label>
            <div class="flex gap-2">
                <button class=button_class(Variant::Primary, Size::Md) disabled=save.pending()>
                    "Save"
                </button>
                <button
                    type="button"
                    class=button_class(Variant::Ghost, Size::Md)
                    on:click=move |_| editing.set(false)
                >
                    "Cancel"
                </button>
            </div>
        </form>
    }
}

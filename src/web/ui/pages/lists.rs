//! `/collections` and `/playlists`, and one of either: play it, rename it, delete it, and (for
//! lists made by hand) remove or reorder what's in it.

use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::Deserialize;

use crate::lists::{ItemList, Kind, ListDetails, ListError, ListWithItems};
use crate::media::Item;
use crate::web::ui::components::{
    Input, Size, Variant, button_class, icon, link_button, notice, page_header, textarea,
};
use crate::web::ui::helpers::{parse_id, play_path, pluralize};
use crate::web::ui::media::{GRID_CLASS, list_card, poster_card};
use crate::web::ui::session::Viewer;
use crate::web::ui::view::{Cx, Go, Loaded, Page};

/// Which of the two a page is about.
pub trait ListKind: Send + Sync + 'static {
    const KIND: Kind;
}

pub struct Collections;
pub struct Playlists;

impl ListKind for Collections {
    const KIND: Kind = Kind::Collection;
}

impl ListKind for Playlists {
    const KIND: Kind = Kind::Playlist;
}

fn plural_title(kind: Kind) -> &'static str {
    match kind {
        Kind::Collection => "Collections",
        Kind::Playlist => "Playlists",
    }
}

fn root(kind: Kind) -> String {
    format!("/{}s", kind.as_str())
}

/// Anyone makes playlists; collections are curated by admins.
fn can_edit(kind: Kind, viewer: &Viewer) -> bool {
    kind == Kind::Playlist || viewer.user.is_admin()
}

/// Says why a change failed; a database error ends the view.
fn report<T>(cx: &mut Cx<'_>, result: Result<T, ListError>) -> ViewResult<Option<T>> {
    match result {
        Ok(done) => Ok(Some(done)),
        Err(error @ ListError::Db(_)) => Err(error.into()),
        Err(error) => {
            cx.flash.error(error);
            Ok(None)
        }
    }
}

#[derive(Deserialize)]
pub struct NewList {
    name: String,
}

#[derive(Event)]
pub enum IndexEvent {
    #[event(form)]
    Create(NewList),
}

pub struct Index<K> {
    lists: Vec<ItemList>,
    /// Counts creations, so the form is a new, empty one after each.
    created: u32,
    kind: std::marker::PhantomData<K>,
}

impl<K: ListKind> Page for Index<K> {
    type Params = ();
    type Event = IndexEvent;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Index {
            lists: cx.app.lists.list_lists(cx.viewer.user.id, K::KIND).await?,
            created: 0,
            kind: std::marker::PhantomData,
        }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: IndexEvent) -> ViewResult<(Self, Go)> {
        let IndexEvent::Create(form) = event;
        if !can_edit(K::KIND, cx.viewer) {
            cx.flash.error("You aren't allowed to do that.");
            return Ok((self, Go::Stay));
        }
        let details = ListDetails {
            name: Some(form.name),
            overview: None,
        };
        let made = cx
            .app
            .lists
            .create_list(cx.viewer.user.id, K::KIND, details)
            .await;
        if report(cx, made)?.is_some() {
            self.lists = cx.app.lists.list_lists(cx.viewer.user.id, K::KIND).await?;
            self.created += 1;
        }
        Ok((self, Go::Stay))
    }

    fn title(&self) -> String {
        plural_title(K::KIND).into()
    }

    fn path(&self) -> String {
        root(K::KIND)
    }

    fn render(&self, viewer: &Viewer) -> Rendered {
        let word = K::KIND.as_str();
        let placeholder = format!("New {word}");
        let form = can_edit(K::KIND, viewer).then(|| {
            let id = format!("list-name-{}", self.created);
            html! {
                <form id="new-list-form" phx-submit={IndexEvent::CREATE} class="flex items-start gap-2">
                    {Input {
                        id: &id,
                        name: "name",
                        placeholder: Some(&placeholder),
                        aria_label: Some("Name"),
                        maxlength: Some(200),
                        required: true,
                        ..Default::default()
                    }
                    .render()}
                    <button class={button_class(Variant::Primary, Size::Md)} phx-disable-with="Creating…">
                        "Create"
                    </button>
                </form>
            }
        });
        let none = self.lists.is_empty().then(|| {
            html! {
                <p id="no-lists" class="px-[clamp(16px,4vw,48px)] text-sm text-muted">
                    {format!("No {word}s yet.")}
                </p>
            }
        });
        let cards = keyed(
            &self.lists,
            |list| list.id,
            |list| {
                html! {
                    <li id={format!("lists-{}", list.id)}>
                        {list_card(list, &format!("{}/{}", root(K::KIND), list.id))}
                    </li>
                }
            },
        );
        html! {
            <div>
                {page_header(plural_title(K::KIND), None, form)}
                {none}
                <ul id="lists" class={GRID_CLASS}>{cards}</ul>
            </div>
        }
    }
}

#[derive(Deserialize)]
pub struct Params {
    id: String,
}

#[derive(Deserialize)]
pub struct Details {
    name: String,
    overview: String,
}

#[derive(Event)]
pub enum ShowEvent {
    Edit,
    CancelEdit,
    #[event(form)]
    Save(Details),
    Delete,
    Remove {
        id: i64,
    },
    Move {
        id: i64,
        by: i64,
    },
}

pub struct Show<K> {
    id: String,
    view: Option<ListWithItems>,
    editing: bool,
    kind: std::marker::PhantomData<K>,
}

async fn read(cx: &Cx<'_>, kind: Kind, id: &str) -> ViewResult<Option<ListWithItems>> {
    let Some(id) = parse_id(id) else {
        return Ok(None);
    };
    match cx.app.lists.get_list(cx.viewer.user.id, kind, id).await {
        Ok(view) => Ok(Some(view)),
        Err(ListError::NotFound) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The ids with the one `by` places from `id` swapped with it, if there is one there.
fn swapped(items: &[Item], id: i64, by: i64) -> Option<Vec<i64>> {
    let mut ids: Vec<i64> = items.iter().map(|item| item.id).collect();
    let from = ids.iter().position(|other| *other == id)?;
    let to = usize::try_from(from as i64 + by)
        .ok()
        .filter(|to| *to < ids.len())?;
    ids.swap(from, to);
    Some(ids)
}

fn member(item: &Item, kind: Kind, editable: bool) -> Rendered {
    let button = || button_class(Variant::Ghost, Size::Sm);
    let moves = (kind == Kind::Playlist).then(|| {
        html! {
            <button
                class={button()}
                phx-click={ShowEvent::Move { id: item.id, by: -1 }}
                aria-label={format!("Move {} earlier", item.title)}
            >
                "←"
            </button>
            <button
                class={button()}
                phx-click={ShowEvent::Move { id: item.id, by: 1 }}
                aria-label={format!("Move {} later", item.title)}
            >
                "→"
            </button>
        }
    });
    let controls = editable.then(|| {
        html! {
            <div class="mt-2 flex gap-1">
                {moves}
                <button class={button()} phx-click={ShowEvent::Remove { id: item.id }}>"Remove"</button>
            </div>
        }
    });
    html! {
        <li id={format!("items-{}", item.id)}>
            {poster_card("items", item)}
            {controls}
        </li>
    }
}

impl<K: ListKind> Page for Show<K> {
    type Params = Params;
    type Event = ShowEvent;

    async fn load(cx: &mut Cx<'_>, params: Params) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Show {
            view: read(cx, K::KIND, &params.id).await?,
            id: params.id,
            editing: false,
            kind: std::marker::PhantomData,
        }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: ShowEvent) -> ViewResult<(Self, Go)> {
        let Some(view) = &self.view else {
            return Ok((self, Go::Stay));
        };
        let (user, kind, id) = (cx.viewer.user.id, K::KIND, view.list.id);
        if !can_edit(kind, cx.viewer) {
            cx.flash.error("You aren't allowed to do that.");
            return Ok((self, Go::Stay));
        }
        let changed = match event {
            ShowEvent::Edit => {
                self.editing = true;
                false
            }
            ShowEvent::CancelEdit => {
                self.editing = false;
                false
            }
            ShowEvent::Save(details) => {
                let details = ListDetails {
                    name: Some(details.name),
                    overview: Some(Some(details.overview)),
                };
                let saved = cx.app.lists.update_list(user, kind, id, details).await;
                let saved = report(cx, saved)?.is_some();
                self.editing = !saved;
                saved
            }
            ShowEvent::Delete => {
                let deleted = cx.app.lists.delete_list(user, kind, id).await;
                if report(cx, deleted)?.is_some() {
                    return Ok((self, Go::Navigate(root(kind))));
                }
                false
            }
            ShowEvent::Remove { id: item } => {
                let removed = cx.app.lists.remove_item(user, kind, id, item).await;
                report(cx, removed)?.is_some()
            }
            // The API sets a playlist's order as a whole, so swap here and send every id.
            ShowEvent::Move { id: item, by } => match swapped(&view.items, item, by) {
                Some(ids) => {
                    let ordered = cx.app.lists.set_items(user, id, &ids).await;
                    report(cx, ordered)?.is_some()
                }
                None => false,
            },
        };
        if changed {
            self.view = read(cx, kind, &self.id).await?;
        }
        Ok((self, Go::Stay))
    }

    async fn reload(mut self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        self.view = read(cx, K::KIND, &self.id).await?;
        Ok(self)
    }

    fn title(&self) -> String {
        self.view.as_ref().map_or_else(
            || format!("No such {}", K::KIND.as_str()),
            |v| v.list.name.clone(),
        )
    }

    fn path(&self) -> String {
        format!("{}/{}", root(K::KIND), self.id)
    }

    fn render(&self, viewer: &Viewer) -> Rendered {
        let kind = K::KIND;
        let Some(view) = &self.view else {
            return notice("no-list", &self.title(), None);
        };
        let list = &view.list;
        let editable = can_edit(kind, viewer);
        let members_editable = editable && list.source == "manual";
        let play = view.items.iter().find_map(play_path).map(|to| {
            link_button(
                Some("play-list"),
                &to,
                Variant::Primary,
                html! { {icon("hero-play-solid", "size-4")}" Play" },
            )
        });
        let edit = editable.then(|| {
            html! {
                <button id="edit-list" class={button_class(Variant::Ghost, Size::Md)} phx-click={ShowEvent::Edit}>
                    "Edit"
                </button>
                <button
                    id="delete-list"
                    class={button_class(Variant::Danger, Size::Md)}
                    phx-click={ShowEvent::Delete}
                    data-confirm={format!("Delete this {}?", kind.as_str())}
                >
                    "Delete"
                </button>
            }
        });
        let count = html! {
            {pluralize(list.item_count, "item")}
            {(list.source == "tmdb").then_some(" · From TMDB")}
        };
        let overview = list.overview.as_ref().map(|overview| {
            html! {
                <p class="-mt-2 mb-6 max-w-3xl px-[clamp(16px,4vw,48px)] text-ink/80">{overview}</p>
            }
        });
        let form = self.editing.then(|| {
            html! {
                <form id="edit-list-form" phx-submit={ShowEvent::SAVE} class="mb-8 max-w-xl px-[clamp(16px,4vw,48px)]">
                    {Input {
                        id: "list-name",
                        name: "name",
                        label: Some("Name"),
                        value: &list.name,
                        maxlength: Some(200),
                        required: true,
                        ..Default::default()
                    }
                    .render()}
                    {textarea(
                        "list-overview",
                        "overview",
                        "Description",
                        list.overview.as_deref().unwrap_or_default(),
                        3,
                    )}
                    <div class="flex gap-2">
                        <button class={button_class(Variant::Primary, Size::Md)} phx-disable-with="Saving…">
                            "Save"
                        </button>
                        <button
                            type="button"
                            class={button_class(Variant::Ghost, Size::Md)}
                            phx-click={ShowEvent::CancelEdit}
                        >
                            "Cancel"
                        </button>
                    </div>
                </form>
            }
        });
        let none = view.items.is_empty().then(|| {
            html! {
                <p id="list-empty" class="px-[clamp(16px,4vw,48px)] text-sm text-muted">
                    "Nothing in it yet."
                </p>
            }
        });
        let items = keyed(
            &view.items,
            |item| item.id,
            |item| member(item, kind, members_editable),
        );
        html! {
            <div>
                {page_header(&list.name, Some(count), Some(html! { {play}{edit} }))}
                {overview}
                {form}
                {none}
                <ul id="list-items" class={GRID_CLASS}>{items}</ul>
            </div>
        }
    }
}

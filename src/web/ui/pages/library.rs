//! Every show and movie in a library by title, loading more as you scroll.

use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::Deserialize;

use crate::media::{Item, Library, ListOptions};
use crate::web::ui::components::{notice, page_header};
use crate::web::ui::helpers::{parse_id, pluralize};
use crate::web::ui::media::{GRID_CLASS, poster_card};
use crate::web::ui::session::Viewer;
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const PAGE_SIZE: i64 = 60;

#[derive(Deserialize)]
pub struct Params {
    id: String,
}

#[derive(Event)]
pub enum LibraryEvent {
    LoadMore,
}

struct Shown {
    library: Library,
    items: Vec<Item>,
    total: i64,
}

pub struct LibraryPage {
    id: String,
    shown: Option<Shown>,
}

async fn fetch(
    cx: &Cx<'_>,
    library_id: i64,
    offset: i64,
    limit: i64,
) -> ViewResult<(Vec<Item>, i64)> {
    let options = ListOptions {
        limit,
        offset,
        ..Default::default()
    };
    let page = cx
        .app
        .media
        .list_library_items(&cx.viewer.scope(), library_id, &options)
        .await?;
    Ok((page.items, page.total))
}

impl Page for LibraryPage {
    type Params = Params;
    type Event = LibraryEvent;

    async fn load(cx: &mut Cx<'_>, params: Params) -> ViewResult<Loaded<Self>> {
        let library = match parse_id(&params.id) {
            Some(id) => cx.app.media.load_library(id).await?,
            None => None,
        };
        let shown = match library {
            Some(library) => {
                let (items, total) = fetch(cx, library.id, 0, PAGE_SIZE).await?;
                Some(Shown {
                    library,
                    items,
                    total,
                })
            }
            None => None,
        };
        Ok(Loaded::Show(LibraryPage {
            id: params.id,
            shown,
        }))
    }

    async fn handle(self, cx: &mut Cx<'_>, event: LibraryEvent) -> ViewResult<(Self, Go)> {
        let LibraryEvent::LoadMore = event;
        let shown = match self.shown {
            Some(mut shown) => {
                let loaded = shown.items.len() as i64;
                let (items, total) = fetch(cx, shown.library.id, loaded, PAGE_SIZE).await?;
                // A short page means the library shrank since it was counted: that's all.
                let short = (items.len() as i64) < PAGE_SIZE;
                // Items added since the first page can push one shown already into this one.
                let seen: std::collections::HashSet<i64> =
                    shown.items.iter().map(|item| item.id).collect();
                shown
                    .items
                    .extend(items.into_iter().filter(|item| !seen.contains(&item.id)));
                shown.total = if short {
                    shown.items.len() as i64
                } else {
                    total
                };
                Some(shown)
            }
            None => None,
        };
        Ok((LibraryPage { id: self.id, shown }, Go::Stay))
    }

    /// Reads again as many items as are shown, so the scroll position holds.
    async fn reload(mut self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        if let Some(shown) = &mut self.shown {
            let count = (shown.items.len() as i64).max(PAGE_SIZE);
            (shown.items, shown.total) = fetch(cx, shown.library.id, 0, count).await?;
        }
        Ok(self)
    }

    fn title(&self) -> String {
        self.shown
            .as_ref()
            .map_or_else(|| "No such library".into(), |s| s.library.name.clone())
    }

    fn path(&self) -> String {
        format!("/libraries/{}", self.id)
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let Some(shown) = &self.shown else {
            return notice("no-library", "No such library", None);
        };
        let empty = (shown.total == 0).then(|| {
            html! {
                <p id="library-empty" class="px-[clamp(16px,4vw,48px)] text-sm text-muted">
                    "Nothing scanned yet."
                </p>
            }
        });
        let items = keyed(
            &shown.items,
            |item| item.id,
            |item| html! { <li id={format!("items-{}", item.id)}>{poster_card("items", item)}</li> },
        );
        // The client asks for the next page as the end of the grid comes into view.
        let grid = if (shown.items.len() as i64) < shown.total {
            html! {
                <ul id="library-items" phx-viewport-bottom={LibraryEvent::LoadMore} class={GRID_CLASS}>
                    {items}
                </ul>
            }
        } else {
            html! { <ul id="library-items" class={GRID_CLASS}>{items}</ul> }
        };
        let count = html! { {pluralize(shown.total, "title")} };
        html! {
            <div>
                {page_header(&shown.library.name, Some(count), None)}
                {empty}
                {grid}
            </div>
        }
    }
}

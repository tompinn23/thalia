//! Search results. The query lives in the URL (`/search?q=…`): typing patches the URL, and
//! the page searches for what's there, so results can be shared and Back works.

use lv::{Event, Rendered, ViewResult, html};
use serde::Deserialize;

use crate::media::Item;
use crate::web::params;
use crate::web::ui::components::{FIELD_CLASS, page_header};
use crate::web::ui::helpers::{pluralize, search_path};
use crate::web::ui::media::poster_grid;
use crate::web::ui::session::Viewer;
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const LIMIT: i64 = 120;

#[derive(Deserialize)]
pub struct Params {
    q: Option<String>,
}

#[derive(Deserialize)]
pub struct Query {
    q: String,
}

#[derive(Event)]
pub enum SearchEvent {
    #[event(form)]
    Search(Query),
}

pub struct Search {
    query: String,
    items: Vec<Item>,
    total: i64,
}

async fn find(cx: &Cx<'_>, params: Params) -> ViewResult<Search> {
    let query = params.q.unwrap_or_default().trim().to_string();
    let (items, total) = if query.is_empty() {
        (vec![], 0)
    } else {
        let page = params::Page {
            limit: LIMIT,
            offset: 0,
        };
        let found = cx
            .app
            .media
            .search(&cx.viewer.scope(), &query, page)
            .await?;
        (found.items, found.total)
    };
    Ok(Search {
        query,
        items,
        total,
    })
}

impl Page for Search {
    type Params = Params;
    type Event = SearchEvent;

    async fn load(cx: &mut Cx<'_>, params: Params) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(find(cx, params).await?))
    }

    async fn handle(self, _cx: &mut Cx<'_>, event: SearchEvent) -> ViewResult<(Self, Go)> {
        let SearchEvent::Search(form) = event;
        Ok((self, Go::Patch(search_path(&form.q))))
    }

    async fn params(self, cx: &mut Cx<'_>, params: Params) -> ViewResult<Self> {
        find(cx, params).await
    }

    async fn reload(self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        let params = Params {
            q: Some(self.query),
        };
        find(cx, params).await
    }

    fn title(&self) -> String {
        match self.query.as_str() {
            "" => "Search".into(),
            query => format!("{query} · Search"),
        }
    }

    fn path(&self) -> String {
        "/search".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let query = &self.query;
        let summary = if query.is_empty() {
            "Type a title.".to_string()
        } else if self.total == 0 {
            format!("Nothing matches “{query}”.")
        } else {
            format!("{} for “{query}”", pluralize(self.total, "result"))
        };
        let form = html! {
            <form
                id="search-form"
                phx-change={SearchEvent::SEARCH}
                phx-submit={SearchEvent::SEARCH}
                class="w-full max-w-md"
            >
                <div class="mb-3">
                    <input
                        type="search"
                        id="search-q"
                        name="q"
                        value={query.as_str()}
                        placeholder="Title"
                        autocomplete="off"
                        phx-debounce="250"
                        autofocus
                        class={FIELD_CLASS}
                    >
                </div>
            </form>
        };
        html! {
            <div>
                {page_header("Search", Some(html! { {summary} }), Some(form))}
                {poster_grid("search-results", &self.items)}
            </div>
        }
    }
}

//! A movie: its details, a Play button, what its files are, and its cast and crew.

use lv::{Rendered, ViewResult, html};
use serde::Deserialize;

use crate::lists::{ItemList, Kind};
use crate::media::{ItemType, Person, WatchInfo};
use crate::web::ui::actions::{menu, watchlist_button};
use crate::web::ui::components::{
    TagKind, Variant, fragments, icon, link_button, notice, progress_bar, tag,
};
use crate::web::ui::helpers::{file_badges, item_subtitle, parse_id, played, progress, time_left};
use crate::web::ui::media::{MenuSize, credits, item_hero, item_menu};
use crate::web::ui::session::Viewer;
use crate::web::ui::view::{Cx, Go, Loaded, NoEvent, Page};

#[derive(Deserialize)]
pub struct Params {
    id: String,
}

struct Shown {
    info: WatchInfo,
    people: Vec<Person>,
    listed: bool,
}

pub struct Movie {
    id: String,
    shown: Option<Shown>,
    playlists: Vec<ItemList>,
}

async fn read(cx: &Cx<'_>, id: String) -> ViewResult<Movie> {
    let info = match parse_id(&id) {
        Some(id) => cx.app.media.get_watch_info(&cx.viewer.scope(), id).await?,
        None => None,
    };
    let shown = match info.filter(|info| info.item.item_type == ItemType::Movie) {
        Some(info) => Some(Shown {
            people: cx.app.media.people(info.item.id).await?,
            listed: cx
                .app
                .media
                .is_watchlisted(cx.viewer.user.id, info.item.id)
                .await?,
            info,
        }),
        None => None,
    };
    let playlists = cx
        .app
        .lists
        .list_lists(cx.viewer.user.id, Kind::Playlist)
        .await?;
    Ok(Movie {
        id,
        shown,
        playlists,
    })
}

impl Page for Movie {
    type Params = Params;
    type Event = NoEvent;

    async fn load(cx: &mut Cx<'_>, params: Params) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(read(cx, params.id).await?))
    }

    async fn handle(self, _cx: &mut Cx<'_>, event: NoEvent) -> ViewResult<(Self, Go)> {
        match event {}
    }

    async fn reload(self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        read(cx, self.id).await
    }

    fn title(&self) -> String {
        self.shown
            .as_ref()
            .map_or_else(|| "No such movie".into(), |s| s.info.item.title.clone())
    }

    fn path(&self) -> String {
        format!("/movies/{}", self.id)
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let Some(Shown {
            info,
            people,
            listed,
        }) = &self.shown
        else {
            return notice("no-movie", "No such movie", None);
        };
        let item = &info.item;
        let facts = [Some(item_subtitle(item)), time_left(item)]
            .into_iter()
            .flatten()
            .collect();
        let bar = progress(item).map(|value| progress_bar(Some(value), "mt-5 max-w-sm"));
        let label = if progress(item).is_some() {
            " Resume"
        } else if played(item) {
            " Watch again"
        } else {
            " Play"
        };
        let actions = html! {
            {link_button(
                Some("play"),
                &format!("/watch/{}", item.id),
                Variant::Primary,
                html! { {icon("hero-play-solid", "size-4")}{label} },
            )}
            {watchlist_button(item.id, *listed)}
            {item_menu(
                "movie-menu",
                &format!("More actions for {}", item.title),
                menu(item, "", &self.playlists),
                MenuSize::Large,
            )}
        };
        let files = info
            .files
            .iter()
            .map(|file| {
                let badges = file_badges(file)
                    .into_iter()
                    .map(|badge| html! { <li>{tag(TagKind::Plain, badge)}</li> })
                    .collect();
                html! {
                    <ul class="flex flex-wrap gap-2 px-[clamp(16px,4vw,48px)] pb-2" aria-label="File details">
                        {fragments(badges)}
                    </ul>
                }
            })
            .collect();
        html! {
            <div>
                {item_hero(item, "movie-hero", facts, bar, actions)}
                {fragments(files)}
                {credits(item, people, "movie-credits")}
            </div>
        }
    }
}

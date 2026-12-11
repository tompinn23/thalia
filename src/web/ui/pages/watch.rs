//! The player page, and a show's play button.
//!
//! The `Player` hook (assets/js/hooks/player.js) builds the player (assets/js/player) in a
//! `phx-update="ignore"` container, from the item in its data attributes, and plays it over
//! the JSON API as the signed-in browser. The one message back is `next`, which moves on to
//! the next episode.

use lv::{Event, Rendered, ViewResult, html};
use serde::Deserialize;

use crate::media::{Item, ItemType, WatchInfo};
use crate::web::ui::components::notice;
use crate::web::ui::helpers::{episode_label, image_url, item_path, join, parse_id};
use crate::web::ui::session::Viewer;
use crate::web::ui::view::{Cx, Go, Loaded, NoEvent, Page};

const POSTER_WIDTH: u32 = 1920;
const NEXT_ART_WIDTH: u32 = 320;

#[derive(Deserialize)]
pub struct Params {
    id: String,
}

#[derive(Event)]
pub enum WatchEvent {
    Next,
}

pub struct Watch {
    id: String,
    info: Option<WatchInfo>,
    next: Option<Item>,
}

fn episode_line(item: &Item) -> String {
    join([episode_label(item), item.title.clone()])
}

fn player(info: &WatchInfo, next: Option<&Item>) -> Rendered {
    let item = &info.item;
    let show = info.show.as_ref();
    // An episode is titled by its show, a movie by itself.
    let title = &show.unwrap_or(item).title;
    let subtitle = match show {
        None => item.year.map(|y| y.to_string()),
        Some(_) => Some(episode_line(item)),
    };
    let poster = image_url(item, "backdrop", POSTER_WIDTH)
        .or_else(|| show.and_then(|s| image_url(s, "backdrop", POSTER_WIDTH)))
        .or_else(|| image_url(item, "thumb", POSTER_WIDTH));
    let next_art = next.and_then(|next| {
        image_url(next, "thumb", NEXT_ART_WIDTH)
            .or_else(|| show.and_then(|s| image_url(s, "backdrop", NEXT_ART_WIDTH)))
    });
    html! {
        <div
            id="player"
            phx-hook="Player"
            phx-update="ignore"
            class="player"
            data-item-id={item.id}
            data-start-ms={item.watch.as_ref().map_or(0, |w| w.position_ms)}
            data-duration-ms={item.duration_ms}
            data-title={title.as_str()}
            data-subtitle={subtitle}
            data-poster={poster}
            data-back={item_path(show.unwrap_or(item))}
            data-next-label={next.map(episode_line)}
            data-next-art={next_art}
        ></div>
    }
}

impl Page for Watch {
    type Params = Params;
    type Event = WatchEvent;

    async fn load(cx: &mut Cx<'_>, params: Params) -> ViewResult<Loaded<Self>> {
        let scope = cx.viewer.scope();
        let info = match parse_id(&params.id) {
            Some(id) => cx.app.media.get_watch_info(&scope, id).await?,
            None => None,
        };
        let info = info.filter(|i| matches!(i.item.item_type, ItemType::Movie | ItemType::Episode));
        let next = match &info {
            Some(info) => cx.app.media.next_episode(&scope, &info.item).await?,
            None => None,
        };
        Ok(Loaded::Show(Watch {
            id: params.id,
            info,
            next,
        }))
    }

    async fn handle(self, _cx: &mut Cx<'_>, event: WatchEvent) -> ViewResult<(Self, Go)> {
        let WatchEvent::Next = event;
        let go = match &self.next {
            Some(next) => Go::Navigate(format!("/watch/{}", next.id)),
            None => Go::Stay,
        };
        Ok((self, go))
    }

    fn title(&self) -> String {
        match &self.info {
            None => "Nothing to play".into(),
            Some(info) => match &info.show {
                None => info.item.title.clone(),
                Some(show) => format!("{} · {}", show.title, info.item.title),
            },
        }
    }

    fn path(&self) -> String {
        format!("/watch/{}", self.id)
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        match &self.info {
            None => notice("nothing-to-play", "Nothing to play here", None),
            Some(info) => html! { <div>{player(info, self.next.as_ref())}</div> },
        }
    }
}

/// `/play/{id}`: straight to the episode in progress or the next unwatched one, else to the
/// show page.
pub struct Play;

impl Page for Play {
    type Params = Params;
    type Event = NoEvent;

    async fn load(cx: &mut Cx<'_>, params: Params) -> ViewResult<Loaded<Self>> {
        let page = match parse_id(&params.id) {
            Some(id) => {
                cx.app
                    .media
                    .get_show_page(&cx.viewer.scope(), id, None)
                    .await?
            }
            None => None,
        };
        Ok(match page {
            Some(page) => Loaded::Redirect(match page.up_next {
                Some(up_next) => format!("/watch/{}", up_next.episode.id),
                None => format!("/shows/{}", page.show.id),
            }),
            None => Loaded::Show(Play),
        })
    }

    async fn handle(self, _cx: &mut Cx<'_>, event: NoEvent) -> ViewResult<(Self, Go)> {
        match event {}
    }

    fn title(&self) -> String {
        "Can't play this show".into()
    }

    fn path(&self) -> String {
        "/play".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        notice("cant-play", "Can't play this show", None)
    }
}

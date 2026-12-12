//! The "⋯" menu on movies, shows, seasons and episodes: mark as watched, add to a playlist.
//! [`super::view::Live`] handles its events for every page and reloads the page when
//! something changed.

use lv::{Event, Js, Rendered, ViewResult, html};

use super::components::{Size, Variant, button_class, icon};
use super::helpers::played;
use super::view::Cx;
use crate::lists::{ItemList, Kind};
use crate::media::{Item, ItemType};

#[derive(Clone, Copy, Event)]
pub enum ItemEvent {
    SetWatched { id: i64, watched: bool },
    AddToPlaylist { id: i64, list: i64 },
    SetWatchlisted { id: i64, listed: bool },
}

impl ItemEvent {
    /// Does it, saying how it went. Whether something changed.
    pub async fn apply(self, cx: &mut Cx<'_>) -> ViewResult<bool> {
        let done = match self {
            ItemEvent::SetWatchlisted { id, listed } => cx
                .app
                .media
                .set_watchlisted(&cx.viewer.scope(), id, listed)
                .await
                .map(|()| {
                    if listed {
                        "Added to your watchlist."
                    } else {
                        "Removed from your watchlist."
                    }
                }),
            ItemEvent::SetWatched { id, watched } => cx
                .app
                .media
                .set_watched(&cx.viewer.scope(), id, watched)
                .await
                .map(|_| {
                    if watched {
                        "Marked as watched."
                    } else {
                        "Marked as unwatched."
                    }
                }),
            ItemEvent::AddToPlaylist { id, list } => cx
                .app
                .lists
                .add_items(cx.viewer.user.id, Kind::Playlist, list, &[id])
                .await
                .map(|_| "Added to the playlist.")
                .map_err(Into::into),
        };
        match done {
            Ok(message) => cx.flash.info(message),
            Err(error) => {
                cx.flash.error(error);
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// The button that puts a movie or show on the watchlist, filled while it's there.
pub fn watchlist_button(id: i64, listed: bool) -> Rendered {
    let name = if listed {
        "hero-bookmark-solid"
    } else {
        "hero-bookmark"
    };
    html! {
        <button
            id="watchlist"
            type="button"
            aria-pressed={if listed { "true" } else { "false" }}
            phx-click={Js::push(ItemEvent::SetWatchlisted { id, listed: !listed })}
            class={button_class(Variant::Ghost, Size::Md)}
        >
            {icon(name, "size-4")}
            " Watchlist"
        </button>
    }
}

/// One entry of a menu.
pub struct Action {
    pub label: String,
    pub event: ItemEvent,
}

pub fn watched_action(item: &Item, noun: &str) -> Action {
    let watched = !played(item);
    let state = if watched { "watched" } else { "unwatched" };
    Action {
        label: format!("Mark{noun} as {state}"),
        event: ItemEvent::SetWatched {
            id: item.id,
            watched,
        },
    }
}

/// The menu for an item. `noun` names it in "Mark … as watched" (" show", " season" or "").
pub fn menu(item: &Item, noun: &str, playlists: &[ItemList]) -> Vec<Action> {
    let playable = matches!(item.item_type, ItemType::Movie | ItemType::Episode);
    let adds = playlists.iter().filter(|_| playable).map(|list| Action {
        label: format!("Add to {}", list.name),
        event: ItemEvent::AddToPlaylist {
            id: item.id,
            list: list.id,
        },
    });
    std::iter::once(watched_action(item, noun))
        .chain(adds)
        .collect()
}

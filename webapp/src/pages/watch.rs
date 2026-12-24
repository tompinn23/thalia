//! Plays a movie or an episode. The player covers the whole page.

use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::NavigateOptions;
use leptos_router::hooks::use_navigate;

use crate::api::{self, ApiResult, Item, ItemDetail, ItemType};
use crate::components::Notice;
use crate::format::{episode_label, image_url, item_path, join, watch_path};
use crate::pages::{loaded, page_of};
use crate::player::{NextItem, PlayerItem, PlayerView};

const POSTER_WIDTH: u32 = 1920;
const NEXT_ART_WIDTH: u32 = 320;
const MISSING: &str = "Nothing to play here";

#[derive(Clone)]
struct Playing {
    detail: ItemDetail,
    /// An episode's.
    show: Option<Item>,
}

async fn load(id: i64) -> ApiResult<Playing> {
    let detail = api::item(id).await?;
    let show = match (detail.item.item_type, detail.ancestors.first()) {
        (ItemType::Episode, Some(show)) => Some(api::item(show.id).await?.item),
        _ => None,
    };
    Ok(Playing { detail, show })
}

fn episode_line(item: &Item) -> String {
    join([episode_label(item), item.title.clone()])
}

fn player_item(Playing { detail, show }: &Playing) -> PlayerItem {
    let item = &detail.item;
    // An episode is titled by its show, a movie by itself.
    let top = show.as_ref().unwrap_or(item);
    let show_backdrop = |width| {
        show.as_ref()
            .and_then(|show| image_url(show, "backdrop", width))
    };
    PlayerItem {
        id: item.id,
        start_ms: item.watch.position_ms,
        duration_ms: item.duration_ms,
        title: top.title.clone(),
        subtitle: match show {
            Some(_) => Some(episode_line(item)),
            None => item.year.map(|year| year.to_string()),
        },
        poster: image_url(item, "backdrop", POSTER_WIDTH)
            .or_else(|| show_backdrop(POSTER_WIDTH))
            .or_else(|| image_url(item, "thumb", POSTER_WIDTH)),
        back_path: item_path(top).expect("a movie, show or episode has a page"),
        next: detail.next_episode.as_ref().map(|next| NextItem {
            label: episode_line(next),
            art: image_url(next, "thumb", NEXT_ART_WIDTH).or_else(|| show_backdrop(NEXT_ART_WIDTH)),
        }),
    }
}

#[component]
pub fn WatchPage() -> impl IntoView {
    page_of(MISSING, |id| {
        let playing = LocalResource::new(move || load(id));
        loaded(watch_path(id), playing, MISSING, |playing| {
            if !matches!(
                playing.detail.item.item_type,
                ItemType::Movie | ItemType::Episode
            ) {
                return view! { <Notice id="not-found" title=MISSING /> }.into_any();
            }
            view! { <Player playing /> }.into_any()
        })
        .into_any()
    })
}

#[component]
fn Player(playing: Playing) -> impl IntoView {
    let title = match &playing.show {
        Some(show) => format!("{} · {}", show.title, playing.detail.item.title),
        None => playing.detail.item.title.clone(),
    };
    let next = playing.detail.next_episode.as_ref().map(|next| next.id);
    let navigate = use_navigate();
    let on_next = Callback::new(move |()| {
        if let Some(next) = next {
            // The router puts the base in front of it.
            let options = NavigateOptions {
                // Back leaves the player, whichever episode it got to.
                replace: true,
                ..Default::default()
            };
            navigate(&format!("/watch/{next}"), options);
        }
    });
    view! {
        <Title text=title />
        <PlayerView item=player_item(&playing) on_next />
    }
}

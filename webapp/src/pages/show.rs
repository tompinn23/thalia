//! A show: its details, a season picker, and that season's episodes. The season is in the URL
//! (`?season=12`), and the tabs change it.

use futures::try_join;
use leptos::prelude::*;
use leptos_meta::Title;
use leptos_router::hooks::use_query_map;

use crate::api::{self, ApiResult, Item, ItemDetail, ItemList, ItemType, ListKind};
use crate::changes::use_changes;
use crate::components::{
    Empty, Icon, Loading, Notice, ProgressBar, Size, Tag, TagKind, Variant, button_class,
};
use crate::format::{
    episode_label, format_date, format_duration, image_url, item_subtitle, join, pluralize,
    progress, season_label, show_path, watch_path,
};
use crate::media::{Credits, ItemHero, artwork};
use crate::menu::{Menu, MenuKind, PlaylistEntries, WatchedEntry, WatchlistButton};
use crate::pages::{failed, loaded, page_of};

const EPISODE_WIDTH: u32 = 320;
const MISSING: &str = "No such show";

#[derive(Clone)]
struct Show {
    detail: ItemDetail,
    /// Numbered ones first, then the specials.
    seasons: Vec<Item>,
    playlists: Vec<ItemList>,
}

async fn load(id: i64) -> ApiResult<Show> {
    let (detail, mut seasons, playlists) = try_join!(
        api::item(id),
        api::children(id),
        api::lists(ListKind::Playlist),
    )?;
    seasons.sort_by_key(|season| season.season_number == Some(0));
    Ok(Show {
        detail,
        seasons,
        playlists,
    })
}

#[component]
pub fn ShowPage() -> impl IntoView {
    page_of(MISSING, |id| {
        let changes = use_changes();
        let show = LocalResource::new(move || {
            changes.track();
            load(id)
        });
        loaded(show_path(id), show, MISSING, |show| {
            if show.detail.item.item_type != ItemType::Show {
                return view! { <Notice id="not-found" title=MISSING /> }.into_any();
            }
            view! { <Details show /> }.into_any()
        })
        .into_any()
    })
}

/// "Play S1E1 · Pilot", "Resume S2E4 · …", "Play next S2E5 · …".
fn play_label(episode: &Item, show: &Item) -> String {
    let verb = if progress(episode).is_some() {
        "Resume"
    } else if show.watch.last_played_at.is_some() {
        "Play next"
    } else {
        "Play"
    };
    let label = episode_label(episode).replace(" · ", "");
    join([
        format!("{verb} {label}").trim_end().to_string(),
        episode.title.clone(),
    ])
}

#[component]
fn Details(show: Show) -> impl IntoView {
    let Show {
        detail:
            ItemDetail {
                item,
                people,
                next_up,
                ..
            },
        seasons,
        playlists,
    } = show;
    let (id, title) = (item.id, item.title.clone());
    let facts = vec![
        item.year.map(|year| year.to_string()).unwrap_or_default(),
        item_subtitle(&item),
        item.network.clone().unwrap_or_default(),
    ];
    let play = next_up.as_ref().map(|episode| {
        view! {
            <a
                id="play-next"
                href=watch_path(episode.id)
                class=button_class(Variant::Primary, Size::Md)
            >
                <Icon name="hero-play-solid" class="size-4" />
                {play_label(episode, &item)}
            </a>
        }
    });
    let up_next = next_up.as_ref().map(|episode| episode.id);
    let current_season = next_up.and_then(|episode| episode.parent_id);

    // The one in the URL, else wherever the viewer is up to.
    let query = use_query_map();
    let season = {
        let seasons = seasons.clone();
        Memo::new(move |_| {
            let asked: Option<i64> = query
                .with(|query| query.get("season"))
                .and_then(|id| id.parse().ok());
            let is = |wanted: Option<i64>| seasons.iter().find(|s| Some(s.id) == wanted);
            is(asked)
                .or_else(|| is(current_season))
                .or(seasons.first())
                .cloned()
        })
    };
    let show = item.clone();
    let episodes = move || {
        season.get().map(|season| {
            view! { <Season season show=show.clone() up_next playlists=playlists.clone() /> }
        })
    };
    let none = seasons
        .is_empty()
        .then(|| view! { <Empty id="no-episodes" text="No episodes scanned yet." /> });
    let item = RwSignal::new(item);
    view! {
        <Title text=title.clone() />
        <ItemHero id="show-hero" item facts>
            {play}
            <WatchlistButton item />
            <Menu id="show-menu" label=format!("More actions for {title}") kind=MenuKind::Page>
                <WatchedEntry item />
            </Menu>
        </ItemHero>
        <SeasonTabs show_id=id seasons current=season />
        {none}
        {episodes}
        <Credits item_id=id studio=None people />
    }
}

#[component]
fn SeasonTabs(show_id: i64, seasons: Vec<Item>, current: Memo<Option<Item>>) -> impl IntoView {
    (seasons.len() > 1).then(|| {
        let tabs = seasons
            .into_iter()
            .map(|season| {
                let id = season.id;
                let active =
                    Memo::new(move |_| current.with(|c| c.as_ref().is_some_and(|c| c.id == id)));
                let class = move || {
                    let state = if active.get() {
                        "border-accent text-ink"
                    } else {
                        "border-transparent text-muted hover:text-ink"
                    };
                    format!("-mb-px shrink-0 border-b-2 px-4 py-2 text-sm transition {state}")
                };
                view! {
                    <a
                        id=format!("season-tab-{id}")
                        href=format!("{}?season={id}", show_path(show_id))
                        prop:replace=true
                        data-noscroll=""
                        aria-current=move || active.get().then_some("page")
                        class=class
                    >
                        {season_label(&season)}
                    </a>
                }
            })
            .collect_view();
        view! {
            <nav
                id="season-tabs"
                class="flex gap-1 overflow-x-auto border-b border-line px-[clamp(16px,4vw,48px)]"
                aria-label="Seasons"
            >
                {tabs}
            </nav>
        }
    })
}

#[component]
fn Season(
    season: Item,
    show: Item,
    up_next: Option<i64>,
    playlists: Vec<ItemList>,
) -> impl IntoView {
    let id = season.id;
    let label = season_label(&season);
    let year = season.year.map(|year| format!(" · {year}"));
    let count = pluralize(season.child_count, "episode");
    let season = RwSignal::new(season);
    let episodes = LocalResource::new(move || api::children(id));
    let rows = move || {
        match episodes.get() {
        None => view! { <Loading /> }.into_any(),
        Some(Err(error)) => failed(&error, "No such season"),
        Some(Ok(episodes)) => view! {
            <ol id="episodes">
                {episodes
                    .into_iter()
                    .map(|episode| {
                        view! { <Episode episode show=show.clone() up_next playlists=playlists.clone() /> }
                    })
                    .collect_view()}
            </ol>
        }
        .into_any(),
    }
    };
    view! {
        <header class="flex items-center justify-between gap-4 px-[clamp(16px,4vw,48px)] pt-6 pb-2">
            <div>
                <h2 class="font-display text-xl">{label.clone()}</h2>
                <p class="text-sm text-muted">{count} {year}</p>
            </div>
            <Menu id="season-menu" label=format!("More actions for {label}") kind=MenuKind::Row>
                <WatchedEntry item=season />
            </Menu>
        </header>
        {rows}
    }
}

/// One episode in the list. `up_next` is the one the Play button plays.
#[component]
fn Episode(
    episode: Item,
    show: Item,
    up_next: Option<i64>,
    playlists: Vec<ItemList>,
) -> impl IntoView {
    let id = episode.id;
    let number = episode
        .episode_number
        .map(|number| match episode.season_number {
            Some(0) => format!("Special {number}"),
            _ => format!("{number}."),
        })
        .map(|number| view! { <span class="text-muted">{number}</span> });
    let art = match image_url(&episode, "thumb", EPISODE_WIDTH) {
        Some(_) => artwork(&episode, "thumb", EPISODE_WIDTH, "size-full"),
        None => artwork(&show, "backdrop", EPISODE_WIDTH, "size-full"),
    };
    let body_class = if episode.watch.played {
        "min-w-0 flex-1 opacity-60"
    } else {
        "min-w-0 flex-1"
    };
    let air_date = episode
        .air_date
        .as_deref()
        .and_then(format_date)
        .map(|date| view! { <span>{date}</span> });
    let duration = episode
        .duration_ms
        .map(|ms| view! { <span>{format_duration(ms)}</span> });
    let watched = episode
        .watch
        .played
        .then(|| view! { <span>"✓ Watched"</span> });
    let overview = episode
        .overview
        .clone()
        .map(|text| view! { <p class="mt-2 line-clamp-2 text-sm text-ink/80">{text}</p> });
    let bar = progress(&episode)
        .map(|value| view! { <ProgressBar value class="absolute inset-x-0 bottom-0" /> });
    let title = episode.title.clone();
    let play = format!("Play {} {title}", episode_label(&episode));
    let item = RwSignal::new(episode);
    view! {
        <li
            id=format!("episode-{id}")
            class="group relative flex gap-4 px-[clamp(16px,4vw,48px)] py-3 transition hover:bg-surface"
        >
            <a
                href=watch_path(id)
                class="relative aspect-video w-40 shrink-0 overflow-hidden bg-surface-2 sm:w-56"
                aria-label=play
            >
                {art}
                <span class="absolute inset-0 grid place-items-center bg-black/40 opacity-0 transition group-hover:opacity-100">
                    <Icon name="hero-play-solid" class="size-8" />
                </span>
                {bar}
            </a>
            <div class=body_class>
                <h3 class="font-semibold">
                    {number} " " {title.clone()} " "
                    {(up_next == Some(id))
                        .then(|| view! { <Tag text="Up next" kind=TagKind::Accent /> })}
                </h3>
                <p class="mt-0.5 flex gap-3 text-xs text-muted">{air_date} {duration} {watched}</p>
                {overview}
            </div>
            <Menu
                id=format!("episode-{id}-menu")
                label=format!("More actions for {title}")
                kind=MenuKind::Row
            >
                <WatchedEntry item />
                <PlaylistEntries item_id=id playlists=playlists.clone() />
            </Menu>
        </li>
    }
}

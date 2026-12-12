//! A show: its details, a season picker, and that season's episodes. The season is in the URL
//! (`?season=12`) and the tabs patch it.

use lv::{Rendered, ViewResult, html, keyed};
use serde::Deserialize;

use crate::lists::{ItemList, Kind};
use crate::media::{Item, ShowPage, UpNext};
use crate::web::ui::actions::{menu, watchlist_button};
use crate::web::ui::components::{Variant, fragments, icon, link_button, notice};
use crate::web::ui::helpers::{
    episode_label, item_subtitle, join, parse_id, pluralize, progress, season_label,
};
use crate::web::ui::media::{MenuSize, episode_row, item_hero, item_menu};
use crate::web::ui::session::Viewer;
use crate::web::ui::view::{Cx, Go, Loaded, NoEvent, Page};

#[derive(Deserialize)]
pub struct Params {
    id: String,
    season: Option<String>,
}

pub struct Show {
    id: String,
    season_id: Option<i64>,
    shown: Option<ShowPage>,
    listed: bool,
    playlists: Vec<ItemList>,
}

async fn read(cx: &Cx<'_>, id: String, season_id: Option<i64>) -> ViewResult<Show> {
    let shown = match parse_id(&id) {
        Some(id) => {
            cx.app
                .media
                .get_show_page(&cx.viewer.scope(), id, season_id)
                .await?
        }
        None => None,
    };
    let listed = match &shown {
        Some(page) => {
            cx.app
                .media
                .is_watchlisted(cx.viewer.user.id, page.show.id)
                .await?
        }
        None => false,
    };
    let playlists = cx
        .app
        .lists
        .list_lists(cx.viewer.user.id, Kind::Playlist)
        .await?;
    Ok(Show {
        id,
        season_id,
        shown,
        listed,
        playlists,
    })
}

/// "Play S1E1 · Pilot", "Resume S2E4 · …", "Play next S2E5 · …".
fn play_label(up_next: &UpNext, show: &Item) -> String {
    let episode = &up_next.episode;
    let watched_before = show
        .watch
        .as_ref()
        .is_some_and(|w| w.last_played_at.is_some());
    let verb = if progress(episode).is_some() {
        "Resume"
    } else if watched_before {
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

fn season_tabs(page: &ShowPage) -> Option<Rendered> {
    (page.seasons.len() > 1).then(|| {
        let tabs = keyed(
            &page.seasons,
            |season| season.id,
            |season| {
                let current = page.season.as_ref().is_some_and(|s| s.id == season.id);
                let class = if current {
                    "-mb-px shrink-0 border-b-2 px-4 py-2 text-sm transition border-accent text-ink"
                } else {
                    "-mb-px shrink-0 border-b-2 px-4 py-2 text-sm transition border-transparent text-muted hover:text-ink"
                };
                html! {
                    <a
                        id={format!("season-tab-{}", season.id)}
                        href={format!("/shows/{}?season={}", page.show.id, season.id)}
                        data-phx-link="patch"
                        data-phx-link-state="replace"
                        aria-current={current.then_some("page")}
                        class={class}
                    >
                        {season_label(season)}
                    </a>
                }
            },
        );
        html! {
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

impl Page for Show {
    type Params = Params;
    type Event = NoEvent;

    async fn load(cx: &mut Cx<'_>, params: Params) -> ViewResult<Loaded<Self>> {
        let season = params.season.as_deref().and_then(parse_id);
        Ok(Loaded::Show(read(cx, params.id, season).await?))
    }

    async fn handle(self, _cx: &mut Cx<'_>, event: NoEvent) -> ViewResult<(Self, Go)> {
        match event {}
    }

    async fn params(self, cx: &mut Cx<'_>, params: Params) -> ViewResult<Self> {
        let season = params.season.as_deref().and_then(parse_id);
        read(cx, params.id, season).await
    }

    async fn reload(self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        read(cx, self.id, self.season_id).await
    }

    fn title(&self) -> String {
        self.shown
            .as_ref()
            .map_or_else(|| "No such show".into(), |p| p.show.title.clone())
    }

    fn path(&self) -> String {
        format!("/shows/{}", self.id)
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let Some(page) = &self.shown else {
            return notice("no-show", "No such show", None);
        };
        let show = &page.show;
        let facts = [
            show.year.map(|year| year.to_string()),
            Some(item_subtitle(show)),
            show.network.clone(),
        ]
        .into_iter()
        .flatten()
        .collect();
        let play = page.up_next.as_ref().map(|up_next| {
            link_button(
                Some("play-next"),
                &format!("/watch/{}", up_next.episode.id),
                Variant::Primary,
                html! {
                    {icon("hero-play-solid", "size-4")}
                    " "
                    {play_label(up_next, show)}
                },
            )
        });
        let actions = html! {
            {play}
            {watchlist_button(show.id, self.listed)}
            {item_menu(
                "show-menu",
                &format!("More actions for {}", show.title),
                menu(show, " show", &self.playlists),
                MenuSize::Large,
            )}
        };
        let season = page.season.as_ref().map(|season| {
            let year = season.year.map(|year| format!(" · {year}"));
            html! {
                <header class="flex items-center justify-between gap-4 px-[clamp(16px,4vw,48px)] pt-6 pb-2">
                    <div>
                        <h2 class="font-display text-xl">{season_label(season)}</h2>
                        <p class="text-sm text-muted">
                            {pluralize(page.episodes.len() as i64, "episode")}
                            {year}
                        </p>
                    </div>
                    {item_menu(
                        "season-menu",
                        &format!("More actions for {}", season_label(season)),
                        menu(season, " season", &self.playlists),
                        MenuSize::Normal,
                    )}
                </header>
            }
        });
        let none = page.episodes.is_empty().then(|| {
            html! {
                <p id="no-episodes" class="px-[clamp(16px,4vw,48px)] py-6 text-sm text-muted">
                    "No episodes scanned yet."
                </p>
            }
        });
        let next = page.up_next.as_ref().map(|u| u.episode.id);
        let episodes = page
            .episodes
            .iter()
            .map(|episode| episode_row(episode, show, next == Some(episode.id)))
            .collect();
        html! {
            <div>
                {item_hero(show, "show-hero", facts, None, actions)}
                {season_tabs(page)}
                {season}
                {none}
                <ol id="episodes">{fragments(episodes)}</ol>
            </div>
        }
    }
}

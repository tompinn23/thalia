//! A movie: its details, a Play button, what its files are, and its cast and crew.

use futures::try_join;
use leptos::prelude::*;
use leptos_meta::Title;

use crate::api::{self, ApiResult, ItemDetail, ItemList, ItemType, ListKind, MediaFile};
use crate::changes::use_changes;
use crate::components::{Icon, Notice, Size, Tag, TagKind, Variant, button_class};
use crate::format::{file_badges, item_subtitle, progress, watch_path};
use crate::media::{Credits, ItemHero};
use crate::menu::{Menu, MenuKind, PlaylistEntries, WatchedEntry, WatchlistButton};
use crate::pages::{loaded, page_of};

const MISSING: &str = "No such movie";

#[derive(Clone)]
struct Movie {
    detail: ItemDetail,
    files: Vec<MediaFile>,
    playlists: Vec<ItemList>,
}

async fn load(id: i64) -> ApiResult<Movie> {
    let (detail, files, playlists) = try_join!(
        api::item(id),
        api::item_files(id),
        api::lists(ListKind::Playlist),
    )?;
    Ok(Movie {
        detail,
        files,
        playlists,
    })
}

#[component]
pub fn MoviePage() -> impl IntoView {
    page_of(MISSING, |id| {
        let progress = use_changes().progress;
        let movie = LocalResource::new(move || {
            progress.track();
            load(id)
        });
        loaded(format!("/movies/{id}"), movie, MISSING, |movie| {
            if movie.detail.item.item_type != ItemType::Movie {
                return view! { <Notice id="not-found" title=MISSING /> }.into_any();
            }
            view! { <Details movie /> }.into_any()
        })
        .into_any()
    })
}

#[component]
fn Details(movie: Movie) -> impl IntoView {
    let Movie {
        detail: ItemDetail { item, people, .. },
        files,
        playlists,
    } = movie;
    let id = item.id;
    let title = item.title.clone();
    let studio = item.network.clone();
    let facts = vec![item_subtitle(&item)];
    let item = RwSignal::new(item);
    let play_label = move || {
        item.with(|item| {
            if progress(item).is_some() {
                " Resume"
            } else if item.watch.played {
                " Watch again"
            } else {
                " Play"
            }
        })
    };
    let files = files
        .iter()
        .map(|file| {
            view! {
                <ul class="flex flex-wrap gap-2 px-[clamp(16px,4vw,48px)] pb-2" aria-label="File details">
                    {file_badges(file)
                        .into_iter()
                        .map(|badge| view! { <li><Tag text=badge kind=TagKind::Plain /></li> })
                        .collect_view()}
                </ul>
            }
        })
        .collect_view();
    view! {
        <Title text=title.clone() />
        <ItemHero id="movie-hero" item facts>
            <a id="play" href=watch_path(id) class=button_class(Variant::Primary, Size::Md)>
                <Icon name="hero-play-solid" class="size-4" />
                {play_label}
            </a>
            <WatchlistButton item />
            <Menu id="movie-menu" label=format!("More actions for {title}") kind=MenuKind::Page>
                <WatchedEntry item />
                <PlaylistEntries item_id=id playlists=playlists.clone() />
            </Menu>
        </ItemHero>
        {files}
        <Credits item_id=id studio people />
    }
}

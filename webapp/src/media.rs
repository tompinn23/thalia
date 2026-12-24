//! Artwork, cards, rows and grids of them, the banner of a movie or show, and its credits.

use leptos::prelude::*;

use crate::api::{HomeEntry, Item, ItemType, Person, PersonKind};
use crate::components::{Icon, ProgressBar, Size, Tag, TagKind, Variant, button_class};
use crate::format::{
    capitalize, episode_label, image_url, initials, item_path, item_subtitle, play_path, progress,
    rating_label, time_left, watch_path,
};
use crate::menu::{Menu, MenuKind, WatchedEntry, WatchlistEntry};

const POSTER_WIDTH: u32 = 160;
const CONTINUE_WIDTH: u32 = 300;
const WIDE: u32 = 1920;
const HEADSHOT_WIDTH: u32 = 112;

pub const GRID_CLASS: &str = "grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-x-4 gap-y-6 px-[clamp(16px,4vw,48px)]";

/// An item's artwork, or its initials when it has none of that kind.
pub fn artwork(item: &Item, kind: &str, width: u32, class: &str) -> AnyView {
    match (
        image_url(item, kind, width),
        image_url(item, kind, width * 2),
    ) {
        (Some(src), Some(double)) => {
            let srcset = format!("{src} 1x, {double} 2x");
            view! {
                <img src=src srcset=srcset alt="" loading="lazy" decoding="async" class=format!("object-cover {class}") />
            }
            .into_any()
        }
        _ => view! {
            <div
                class=format!(
                    "grid place-items-center bg-gradient-to-br from-surface-2 to-line font-display text-2xl text-muted/70 {class}",
                )
                aria-hidden="true"
            >
                {initials(&item.title)}
            </div>
        }
        .into_any(),
    }
}

/// The play button over a card's artwork; the rest of the card opens its page.
#[component]
fn PlayLink(to: String, title: String) -> impl IntoView {
    view! {
        <a
            href=to
            aria-label=format!("Play {title}")
            class="absolute inset-0 grid place-items-center bg-black/40 opacity-0 transition duration-200 group-hover:opacity-100 focus-visible:opacity-100"
        >
            <span class="grid size-12 place-items-center rounded-full bg-accent text-accent-ink shadow-lg transition group-hover:scale-105">
                <Icon name="hero-play-solid" class="size-6 translate-x-px" />
            </span>
        </a>
    }
}

/// The menu on a card: watched, and the watchlist where the item can be on it.
#[component]
fn CardMenu(section: &'static str, item: RwSignal<Item>) -> impl IntoView {
    let (id, title, listable) = item.with_untracked(|item| {
        let listable = matches!(item.item_type, ItemType::Movie | ItemType::Show);
        (item.id, item.title.clone(), listable)
    });
    view! {
        <Menu
            id=format!("{section}-card-{id}")
            label=format!("More actions for {title}")
            kind=MenuKind::Card
        >
            <WatchedEntry item />
            {listable.then(|| view! { <WatchlistEntry item /> })}
        </Menu>
    }
}

/// A poster with its title and menu. `section` keeps the menu's id unique on pages showing the
/// item twice.
#[component]
pub fn PosterCard(section: &'static str, #[prop(into)] item: RwSignal<Item>) -> impl IntoView {
    let shown = item.get_untracked();
    let title = shown.title.clone();
    let play = play_path(&shown).map(|to| view! { <PlayLink to title=title.clone() /> });
    let watched = move || {
        item.with(|item| item.watch.played).then(|| {
            view! {
                <span
                    class="absolute top-1.5 left-1.5 grid size-6 place-items-center rounded-full bg-accent text-accent-ink"
                    title="Watched"
                >
                    <Icon name="hero-check-micro" class="size-4" />
                </span>
            }
        })
    };
    let bar = move || {
        item.with(progress)
            .map(|value| view! { <ProgressBar value class="absolute inset-x-0 bottom-0" /> })
    };
    view! {
        <article
            class="group relative w-40"
            title=shown.overview.clone().unwrap_or_else(|| title.clone())
        >
            <div class="relative aspect-[2/3] overflow-hidden bg-surface-2 ring-accent/0 transition group-hover:ring-2 group-hover:ring-accent/70">
                {artwork(&shown, "poster", POSTER_WIDTH, "size-full")}
                {watched}
                {bar}
                {play}
            </div>
            <CardMenu section item />
            <h3 class="mt-2 truncate text-sm font-semibold">
                <a href=item_path(&shown) class="hover:text-accent">
                    {title.clone()}
                </a>
            </h3>
            <p class="truncate text-xs text-muted">{item_subtitle(&shown)}</p>
        </article>
    }
}

/// A grid of posters.
#[component]
pub fn PosterGrid(id: &'static str, items: Vec<Item>) -> impl IntoView {
    view! {
        <ul id=id class=GRID_CLASS>
            {items
                .into_iter()
                .map(|item| {
                    let item_id = item.id;
                    view! {
                        <li id=format!("{id}-{item_id}")>
                            <PosterCard section=id item=RwSignal::new(item) />
                        </li>
                    }
                })
                .collect_view()}
        </ul>
    }
}

const SCROLLER: &str =
    "scroller mt-2 flex gap-4 overflow-x-auto px-[clamp(16px,4vw,48px)] pt-1 pb-3";

/// A titled, sideways-scrolling row of posters.
#[component]
pub fn MediaRow(
    #[prop(into)] id: String,
    section: &'static str,
    title: String,
    items: Vec<Item>,
    #[prop(optional)] see_all: Option<String>,
) -> impl IntoView {
    view! {
        <section id=id class="mt-8">
            <header class="flex items-baseline justify-between px-[clamp(16px,4vw,48px)]">
                <h2 class="font-display text-lg">{title}</h2>
                {see_all
                    .map(|to| {
                        view! {
                            <a href=to class="text-sm text-muted transition hover:text-accent">
                                "See all"
                            </a>
                        }
                    })}
            </header>
            <ul class=SCROLLER>
                {items
                    .into_iter()
                    .map(|item| {
                        view! {
                            <li class="shrink-0">
                                <PosterCard section item=RwSignal::new(item) />
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </section>
    }
}

/// A movie or episode to resume, or the next episode of a show being watched.
#[component]
fn ContinueCard(entry: HomeEntry) -> impl IntoView {
    let HomeEntry { item, show } = entry;
    let top = show.clone().unwrap_or_else(|| item.clone());

    let candidates = [
        (Some(&item), "thumb"),
        (show.as_ref(), "backdrop"),
        (Some(&item), "backdrop"),
        (show.as_ref(), "thumb"),
    ];
    let (art_item, art_kind) = candidates
        .into_iter()
        .find_map(|(item, kind)| {
            let item = item?;
            image_url(item, kind, CONTINUE_WIDTH).map(|_| (item, kind))
        })
        .unwrap_or((&top, "backdrop"));
    let art = artwork(art_item, art_kind, CONTINUE_WIDTH, "size-full");

    let label = episode_label(&item);
    let detail = match (item.item_type, label.is_empty()) {
        (ItemType::Episode, true) => item.title.clone(),
        (ItemType::Episode, false) => format!("{label} · {}", item.title),
        _ => item.year.map(|year| year.to_string()).unwrap_or_default(),
    };
    let part_way = progress(&item);
    let next_up = part_way.is_none().then(|| {
        view! {
            <span class="absolute top-2 left-2 bg-accent px-1.5 py-0.5 text-xs font-bold text-accent-ink">
                "Next up"
            </span>
        }
    });
    let title = top.title.clone();
    view! {
        <article class="group relative w-[300px]">
            <div class="relative aspect-video overflow-hidden bg-surface-2 transition group-hover:ring-2 group-hover:ring-accent/70">
                {art}
                {part_way
                    .map(|value| {
                        view! { <ProgressBar value class="absolute inset-x-0 bottom-0" /> }
                    })}
                {next_up}
                <PlayLink to=watch_path(item.id) title=title.clone() />
            </div>
            <h3 class="mt-2 truncate text-sm font-semibold">
                <a href=item_path(&top) class="hover:text-accent">
                    {title}
                </a>
            </h3>
            <CardMenu section="continue" item=RwSignal::new(top) />
            <p class="flex justify-between gap-2 text-xs text-muted">
                <span class="truncate">{detail}</span>
                {time_left(&item).map(|left| view! { <span class="shrink-0">{left}</span> })}
            </p>
        </article>
    }
}

#[component]
pub fn ContinueRow(entries: Vec<HomeEntry>) -> impl IntoView {
    view! {
        <section id="continue-watching" class="mt-8">
            <h2 class="px-[clamp(16px,4vw,48px)] font-display text-lg">"Continue watching"</h2>
            <ul class=SCROLLER>
                {entries
                    .into_iter()
                    .map(|entry| {
                        view! {
                            <li class="shrink-0">
                                <ContinueCard entry />
                            </li>
                        }
                    })
                    .collect_view()}
            </ul>
        </section>
    }
}

/// The banner at the top of a movie or show's page: `facts` go in its line of facts, and
/// `children` are its buttons.
#[component]
pub fn ItemHero(
    id: &'static str,
    item: RwSignal<Item>,
    facts: Vec<String>,
    children: Children,
) -> impl IntoView {
    let shown = item.get_untracked();
    let backdrop = image_url(&shown, "backdrop", WIDE)
        .map(|_| artwork(&shown, "backdrop", WIDE, "absolute inset-0 size-full"));
    let title = match image_url(&shown, "logo", 480) {
        Some(logo) => {
            view! { <img src=logo alt=shown.title.clone() class="max-h-32 max-w-md" /> }.into_any()
        }
        None => view! { <span>{shown.title.clone()}</span> }.into_any(),
    };
    let original = shown
        .original_title
        .clone()
        .filter(|original| *original != shown.title)
        .map(|original| {
            view! {
                <p id=format!("{id}-original-title") class="mt-2 text-sm text-muted italic">
                    {original}
                </p>
            }
        });
    let certification = shown
        .content_rating
        .clone()
        .map(|rating| view! { <span id=format!("{id}-content-rating")><Tag text=rating kind=TagKind::Plain /></span> });
    let star = shown
        .rating
        .filter(|_| shown.ratings.is_empty())
        .map(|rating| view! { <span class="text-accent">{format!("★ {rating:.1}")}</span> });
    let ratings = shown
        .ratings
        .iter()
        .map(|rating| {
            let (site, score) = rating_label(rating);
            view! {
                <span title=format!("{site}: {score}")>
                    <span class="font-semibold text-ink/80">{site}</span>
                    " "
                    {score.clone()}
                </span>
            }
        })
        .collect_view();
    let genres = (!shown.genres.is_empty()).then(|| {
        view! {
            <ul class="mt-3 flex flex-wrap gap-2">
                {shown
                    .genres
                    .iter()
                    .take(4)
                    .map(|genre| view! { <li><Tag text=genre.clone() kind=TagKind::Plain /></li> })
                    .collect_view()}
            </ul>
        }
    });
    let overview = shown
        .overview
        .clone()
        .map(|overview| view! { <p class="mt-4 leading-relaxed text-ink/90">{overview}</p> });
    let trailer = shown.trailer_url.clone().map(|url| {
        view! {
            <a
                id=format!("{id}-trailer")
                href=url
                target="_blank"
                rel="noopener noreferrer"
                class=button_class(Variant::Ghost, Size::Md)
            >
                <Icon name="hero-film" class="size-4" />
                " Trailer"
            </a>
        }
    });
    let facts = facts
        .into_iter()
        .filter(|fact| !fact.is_empty())
        .map(|fact| view! { <span>{fact}</span> })
        .collect_view();
    let status = shown
        .status
        .as_deref()
        .map(|status| view! { <span id=format!("{id}-status")>{capitalize(status)}</span> });
    view! {
        <section id=id class="relative -mt-16 flex min-h-[70vh] items-end">
            <div class="absolute inset-0 overflow-hidden">
                {backdrop} <div class="absolute inset-0 bg-gradient-to-t from-bg via-bg/70 to-bg/10"></div>
                <div class="absolute inset-0 bg-gradient-to-r from-bg/90 via-bg/30 to-transparent"></div>
            </div>
            <div class="relative max-w-2xl px-[clamp(16px,4vw,48px)] pt-32 pb-10">
                <h1 class="font-display text-4xl leading-tight md:text-5xl">{title}</h1>
                {original}
                <p class="mt-3 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-muted">
                    {certification} {star} {ratings} {facts}
                    {move || item.with(time_left).map(|left| view! { <span>{left}</span> })}
                    {status}
                    {move || {
                        item.with(|item| item.watch.played)
                            .then(|| view! { <span id=format!("{id}-watched")>"✓ Watched"</span> })
                    }}
                </p>
                {genres}
                {overview}
                {move || {
                    item.with(progress).map(|value| view! { <ProgressBar value class="mt-5 max-w-sm" /> })
                }}
                <div class="mt-6 flex flex-wrap items-center gap-3">{children()} {trailer}</div>
            </div>
        </section>
    }
}

fn headshot(item_id: i64, person: &Person, index: usize) -> AnyView {
    if !person.has_image {
        return view! {
            <div
                class="grid size-28 place-items-center rounded-full bg-gradient-to-br from-surface-2 to-line font-display text-2xl text-muted/70 ring-1 ring-line"
                aria-hidden="true"
            >
                {initials(&person.name)}
            </div>
        }
        .into_any();
    }
    let url = |width: u32| format!("/media/items/{item_id}/people/{index}/image?width={width}");
    let srcset = format!("{} 1x, {} 2x", url(HEADSHOT_WIDTH), url(HEADSHOT_WIDTH * 2));
    view! {
        <img
            src=url(HEADSHOT_WIDTH)
            srcset=srcset
            alt=""
            loading="lazy"
            decoding="async"
            class="size-28 rounded-full bg-surface-2 object-cover object-top ring-1 ring-line transition duration-200 group-hover:ring-accent"
        />
    }
    .into_any()
}

/// Each name once, in order.
fn names(people: &[Person], kind: PersonKind) -> Vec<String> {
    let mut names: Vec<String> = vec![];
    for person in people.iter().filter(|p| p.kind == kind) {
        if !names.contains(&person.name) {
            names.push(person.name.clone());
        }
    }
    names
}

/// Who made a movie, and its cast in billing order. Nothing when nobody is known.
#[component]
pub fn Credits(item_id: i64, studio: Option<String>, people: Vec<Person>) -> impl IntoView {
    let facts: Vec<(&str, Vec<String>)> = [
        ("Directed by", names(&people, PersonKind::Director)),
        ("Written by", names(&people, PersonKind::Writer)),
        ("Music by", names(&people, PersonKind::Composer)),
        ("Studio", studio.into_iter().collect()),
    ]
    .into_iter()
    .filter(|(_, names)| !names.is_empty())
    .collect();
    // A headshot's URL names its place in the whole list.
    let cast: Vec<(usize, Person)> = people
        .into_iter()
        .enumerate()
        .filter(|(_, person)| person.kind == PersonKind::Actor)
        .collect();
    if facts.is_empty() && cast.is_empty() {
        return None;
    }
    let cast_class = if facts.is_empty() { "" } else { "mt-8" };
    let facts = (!facts.is_empty()).then(|| {
        view! {
            <dl id="movie-credits-facts" class="grid max-w-3xl grid-cols-[auto_1fr] gap-x-8 gap-y-2 text-sm">
                {facts
                    .into_iter()
                    .map(|(label, names)| {
                        view! {
                            <dt class="text-muted">{label}</dt>
                            <dd>{names.join(", ")}</dd>
                        }
                    })
                    .collect_view()}
            </dl>
        }
    });
    let cast = (!cast.is_empty()).then(|| {
        view! {
            <div class=cast_class>
                <h2 class="font-display text-xl">"Cast"</h2>
                <ul id="movie-credits-cast" class="mt-4 flex gap-5 overflow-x-auto pb-3">
                    {cast
                        .into_iter()
                        .map(|(index, person)| {
                            view! {
                                <li class="group w-28 shrink-0">
                                    {headshot(item_id, &person, index)}
                                    <p
                                        class="mt-2 truncate text-center text-sm font-semibold"
                                        title=person.name.clone()
                                    >
                                        {person.name.clone()}
                                    </p>
                                    {person
                                        .role
                                        .map(|role| {
                                            view! {
                                                <p class="truncate text-center text-xs text-muted" title=role.clone()>
                                                    {role.clone()}
                                                </p>
                                            }
                                        })}
                                </li>
                            }
                        })
                        .collect_view()}
                </ul>
            </div>
        }
    });
    Some(view! {
        <section id="movie-credits" class="px-[clamp(16px,4vw,48px)] py-8">
            {facts} {cast}
        </section>
    })
}

//! calliope's browsing UI: artwork, poster and continue-watching cards, media rows, the home
//! page banner, show and movie headers, and episode rows.

use lv::{Content, Js, Rendered, html, keyed};

use super::actions::{Action, card_actions, watched_action};
use super::components::{
    Size, TagKind, Variant, button_class, fragments, icon, link_button, progress_bar, tag,
};
use super::helpers::{
    capitalize, episode_label, format_duration, image_url, initials, item_path, item_subtitle,
    person_image_url, play_path, played, pluralize, progress, rating_label, time_left,
};
use crate::lists::ItemList;
use crate::media::{HeroSlide, Item, ItemType, Person, WatchEntry};

const POSTER_WIDTH: u32 = 160;
const CONTINUE_WIDTH: u32 = 300;
const EPISODE_WIDTH: u32 = 320;
const WIDE: u32 = 1920;

/// An item's artwork, or its initials when it has none of that kind.
pub fn artwork(item: &Item, kind: &str, width: u32, class: &str) -> Rendered {
    match (
        image_url(item, kind, width),
        image_url(item, kind, width * 2),
    ) {
        (Some(src), Some(double)) => html! {
            <img
                src={src.as_str()}
                srcset={format!("{src} 1x, {double} 2x")}
                alt=""
                loading="lazy"
                decoding="async"
                class={format!("object-cover {class}")}
            >
        },
        _ => html! {
            <div
                class={format!("grid place-items-center bg-gradient-to-br from-surface-2 to-line font-display text-2xl text-muted/70 {class}")}
                aria-hidden="true"
            >
                {initials(&item.title)}
            </div>
        },
    }
}

/// A link to another page, switching views without a page load.
fn go(to: &str, class: &str, content: impl Content) -> Rendered {
    html! {
        <a href={to} data-phx-link="redirect" data-phx-link-state="push" class={class}>
            {content}
        </a>
    }
}

/// The play button over a card's artwork; the rest of the card opens its page.
fn play_link(to: &str, label: &str) -> Rendered {
    html! {
        <a
            href={to}
            data-phx-link="redirect"
            data-phx-link-state="push"
            aria-label={label}
            class="absolute inset-0 grid place-items-center bg-black/40 opacity-0 transition duration-200 group-hover:opacity-100 focus-visible:opacity-100"
        >
            <span class="grid size-12 place-items-center rounded-full bg-accent text-accent-ink shadow-lg transition group-hover:scale-105">
                {icon("hero-play-solid", "size-6 translate-x-px")}
            </span>
        </a>
    }
}

fn card_title(to: Option<&str>, title: &str) -> Rendered {
    let content = match to {
        Some(to) => go(to, "hover:text-accent", title),
        None => html! { <span>{title}</span> },
    };
    html! { <h3 class="mt-2 truncate text-sm font-semibold">{content}</h3> }
}

fn bottom_bar(progress: Option<f64>) -> Option<Rendered> {
    progress.map(|value| progress_bar(Some(value), "absolute inset-x-0 bottom-0"))
}

/// A poster with its title and menu: a movie, show or season. `section` keeps the menu's id
/// unique on pages showing the item twice.
pub fn poster_card(section: &str, item: &Item) -> Rendered {
    let watched = played(item).then(|| {
        html! {
            <span
                class="absolute top-1.5 left-1.5 grid size-6 place-items-center rounded-full bg-accent text-accent-ink"
                title="Watched"
            >
                {icon("hero-check-micro", "size-4")}
            </span>
        }
    });
    let play = play_path(item).map(|to| play_link(&to, &format!("Play {}", item.title)));
    let title = item.overview.as_deref().unwrap_or(&item.title);
    html! {
        <article class="group relative w-40" title={title}>
            <div class="relative aspect-[2/3] overflow-hidden bg-surface-2 ring-accent/0 transition group-hover:ring-2 group-hover:ring-accent/70">
                {artwork(item, "poster", POSTER_WIDTH, "size-full")}
                {watched}
                {bottom_bar(progress(item))}
                {play}
            </div>
            {card_menu(
                &format!("{section}-card-{}", item.id),
                &format!("More actions for {}", item.title),
                card_actions(item, ""),
            )}
            {card_title(item_path(item).as_deref(), &item.title)}
            <p class="truncate text-xs text-muted">{item_subtitle(item)}</p>
        </article>
    }
}

/// A grid of posters, one `<li>` an item.
pub fn poster_grid(id: &str, items: &[Item]) -> Rendered {
    html! {
        <ul id={id} class={GRID_CLASS}>
            {keyed(
                items,
                |item| item.id,
                |item| html! { <li id={format!("{id}-{}", item.id)}>{poster_card(id, item)}</li> },
            )}
        </ul>
    }
}

pub const GRID_CLASS: &str = "grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-x-4 gap-y-6 px-[clamp(16px,4vw,48px)]";

/// A movie or episode to resume, or the next episode of a show being watched.
fn continue_card(entry: &WatchEntry) -> Rendered {
    let item = &entry.item;
    let show = entry.show.as_ref();
    let episode = item.item_type == ItemType::Episode;

    let candidates = [
        (Some(item), "thumb"),
        (show, "backdrop"),
        (Some(item), "backdrop"),
        (show, "thumb"),
    ];
    let (art_item, art_kind) = candidates
        .into_iter()
        .find_map(|(candidate, kind)| candidate.filter(|i| i.has_image(kind)).map(|i| (i, kind)))
        .unwrap_or((show.unwrap_or(item), "backdrop"));

    let label = episode_label(item);
    let detail = match (episode, label.is_empty()) {
        (false, _) => item.year.map(|y| y.to_string()).unwrap_or_default(),
        (true, true) => item.title.clone(),
        (true, false) => format!("{label} · {}", item.title),
    };
    let title = if episode {
        &show.unwrap_or(item).title
    } else {
        &item.title
    };
    let watch = format!("/watch/{}", item.id);
    let href = item_path(show.unwrap_or(item)).unwrap_or_else(|| watch.clone());
    let part_way = progress(item);
    let top = show.unwrap_or(item);
    let noun = if top.item_type == ItemType::Show {
        " show"
    } else {
        ""
    };
    let next_up = part_way.is_none().then(|| {
        html! {
            <span class="absolute top-2 left-2 bg-accent px-1.5 py-0.5 text-xs font-bold text-accent-ink">
                "Next up"
            </span>
        }
    });
    html! {
        <article class="group relative w-[300px]">
            <div class="relative aspect-video overflow-hidden bg-surface-2 transition group-hover:ring-2 group-hover:ring-accent/70">
                {artwork(art_item, art_kind, CONTINUE_WIDTH, "size-full")}
                {bottom_bar(part_way)}
                {next_up}
                {play_link(&watch, &format!("Play {title}"))}
            </div>
            {card_menu(
                &format!("continue-card-{}", item.id),
                &format!("More actions for {title}"),
                card_actions(top, noun),
            )}
            {card_title(Some(&href), title)}
            <p class="flex justify-between gap-2 text-xs text-muted">
                <span class="truncate">{detail}</span>
                {time_left(item).map(|left| html! { <span class="shrink-0">{left}</span> })}
            </p>
        </article>
    }
}

/// A collection or playlist: up to four covers, its name and size.
pub fn list_card(list: &ItemList, to: &str) -> Rendered {
    let covers: Vec<Rendered> = (0..4)
        .map(|slot| match list.cover_item_ids.get(slot) {
            Some(id) => html! {
                <img
                    src={format!("/media/items/{id}/images/poster?width=160")}
                    alt=""
                    loading="lazy"
                    class="size-full bg-surface-2 object-cover"
                >
            },
            None => html! { <span class="bg-surface-2"></span> },
        })
        .collect();
    let source = (list.source == "tmdb").then_some(" · TMDB");
    html! {
        <article class="group w-40">
            <div class="grid aspect-square grid-cols-2 gap-px overflow-hidden bg-line transition group-hover:ring-2 group-hover:ring-accent/70">
                {fragments(covers)}
            </div>
            {card_title(Some(to), &list.name)}
            <p class="text-xs text-muted">{pluralize(list.item_count, "item")}{source}</p>
        </article>
    }
}

const SCROLLER: &str =
    "scroller mt-2 flex gap-4 overflow-x-auto px-[clamp(16px,4vw,48px)] pt-1 pb-3";

/// A titled, sideways-scrolling row of posters.
pub fn media_row(id: &str, title: &str, items: &[Item], see_all: Option<&str>) -> Rendered {
    let see_all = see_all.map(|to| {
        go(
            to,
            "text-sm text-muted transition hover:text-accent",
            "See all",
        )
    });
    html! {
        <section id={id} class="mt-8">
            <header class="flex items-baseline justify-between px-[clamp(16px,4vw,48px)]">
                <h2 class="font-display text-lg">{title}</h2>
                {see_all}
            </header>
            <ul class={SCROLLER}>
                {keyed(
                    items,
                    |item| item.id,
                    |item| html! { <li class="shrink-0">{poster_card(id, item)}</li> },
                )}
            </ul>
        </section>
    }
}

pub fn continue_row(entries: &[WatchEntry]) -> Rendered {
    html! {
        <section id="continue-watching" class="mt-8">
            <h2 class="px-[clamp(16px,4vw,48px)] font-display text-lg">"Continue watching"</h2>
            <ul class={SCROLLER}>
                {keyed(
                    entries,
                    |entry| entry.item.id,
                    |entry| html! { <li class="shrink-0">{continue_card(entry)}</li> },
                )}
            </ul>
        </section>
    }
}

/// The big banner at the top of a movie or show page: backdrop, logo or title, certification,
/// ratings, `facts`, status, overview, `extra`, then `actions` and a Trailer link.
pub fn item_hero(
    item: &Item,
    id: &str,
    facts: Vec<String>,
    extra: Option<Rendered>,
    actions: Rendered,
) -> Rendered {
    let backdrop = item
        .has_image("backdrop")
        .then(|| artwork(item, "backdrop", WIDE, "absolute inset-0 size-full"));
    let title = match image_url(item, "logo", 480) {
        Some(logo) => {
            html! { <img src={logo} alt={item.title.as_str()} class="max-h-32 max-w-md"> }
        }
        None => html! { <span>{item.title.as_str()}</span> },
    };
    let original = item
        .original_title
        .as_ref()
        .filter(|original| **original != item.title)
        .map(|original| {
            html! {
                <p id={format!("{id}-original-title")} class="mt-2 text-sm text-muted italic">
                    {original}
                </p>
            }
        });
    let certification = item.content_rating.as_ref().map(|rating| {
        html! {
            <span id={format!("{id}-content-rating")}>{tag(TagKind::Plain, rating)}</span>
        }
    });
    let star = item
        .rating
        .filter(|_| item.ratings.is_empty())
        .map(|rating| html! { <span class="text-accent">{format!("★ {rating:.1}")}</span> });
    let ratings: Vec<Rendered> = item
        .ratings
        .iter()
        .map(|rating| {
            let (site, score) = rating_label(rating);
            let slug = site.to_lowercase().replace(' ', "-");
            html! {
                <span id={format!("{id}-rating-{slug}")} title={format!("{site}: {score}")}>
                    <span class="font-semibold text-ink/80">{site}</span>
                    " "
                    {score.as_str()}
                </span>
            }
        })
        .collect();
    let facts = fragments(
        facts
            .into_iter()
            .filter(|fact| !fact.is_empty())
            .map(|fact| html! { <span>{fact}</span> })
            .collect(),
    );
    let status = item
        .status
        .as_ref()
        .map(|status| html! { <span id={format!("{id}-status")}>{capitalize(status)}</span> });
    let watched = played(item).then(|| html! { <span>"✓ Watched"</span> });
    let genres = (!item.genres.is_empty()).then(|| {
        html! {
            <ul class="mt-3 flex flex-wrap gap-2">
                {fragments(
                    item.genres
                        .iter()
                        .take(4)
                        .map(|genre| html! { <li>{tag(TagKind::Plain, genre)}</li> })
                        .collect(),
                )}
            </ul>
        }
    });
    let overview = item
        .overview
        .as_ref()
        .map(|overview| html! { <p class="mt-4 leading-relaxed text-ink/90">{overview}</p> });
    let trailer = item.trailer_url.as_ref().map(|url| {
        html! {
            <a
                id={format!("{id}-trailer")}
                href={url}
                target="_blank"
                rel="noopener noreferrer"
                class={button_class(Variant::Ghost, Size::Md)}
            >
                {icon("hero-film", "size-4")}
                " Trailer"
            </a>
        }
    });
    html! {
        <section id={id} class="relative -mt-16 flex min-h-[70vh] items-end">
            <div class="absolute inset-0 overflow-hidden">
                {backdrop}
                <div class="absolute inset-0 bg-gradient-to-t from-bg via-bg/70 to-bg/10"></div>
                <div class="absolute inset-0 bg-gradient-to-r from-bg/90 via-bg/30 to-transparent"></div>
            </div>
            <div class="relative max-w-2xl px-[clamp(16px,4vw,48px)] pt-32 pb-10">
                <h1 class="font-display text-4xl leading-tight md:text-5xl">{title}</h1>
                {original}
                <p class="mt-3 flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-muted">
                    {certification}
                    {star}
                    {fragments(ratings)}
                    {facts}
                    {status}
                    {watched}
                </p>
                {genres}
                {overview}
                {extra}
                <div class="mt-6 flex flex-wrap items-center gap-3">{actions}{trailer}</div>
            </div>
        </section>
    }
}

fn headshot(item: &Item, person: &Person, index: usize) -> Rendered {
    match (
        person_image_url(item, person, index, 112),
        person_image_url(item, person, index, 224),
    ) {
        (Some(src), Some(double)) => html! {
            <img
                src={src.as_str()}
                srcset={format!("{src} 1x, {double} 2x")}
                alt=""
                loading="lazy"
                decoding="async"
                class="size-28 rounded-full bg-surface-2 object-cover object-top ring-1 ring-line transition duration-200 group-hover:ring-accent"
            >
        },
        _ => html! {
            <div
                class="grid size-28 place-items-center rounded-full bg-gradient-to-br from-surface-2 to-line font-display text-2xl text-muted/70 ring-1 ring-line"
                aria-hidden="true"
            >
                {initials(&person.name)}
            </div>
        },
    }
}

/// Who made it, under a movie or show's banner, and the cast in billing order. None when
/// nobody is known.
pub fn credits(item: &Item, people: &[Person], id: &str) -> Option<Rendered> {
    let names = |kind: &str| -> Vec<&str> {
        let mut names: Vec<&str> = vec![];
        for person in people.iter().filter(|p| p.kind == kind) {
            if !names.contains(&person.name.as_str()) {
                names.push(&person.name);
            }
        }
        names
    };
    // A show's network is in its banner already.
    let studio: Vec<&str> = item
        .network
        .as_deref()
        .filter(|_| item.item_type == ItemType::Movie)
        .into_iter()
        .collect();
    let facts: Vec<Rendered> = [
        ("Directed by", names("director")),
        ("Written by", names("writer")),
        ("Music by", names("composer")),
        ("Studio", studio),
    ]
    .into_iter()
    .filter(|(_, names)| !names.is_empty())
    .map(|(label, names)| {
        html! {
            <dt class="text-muted">{label}</dt>
            <dd>{names.join(", ")}</dd>
        }
    })
    .collect();
    // A headshot's URL names its place in the whole list.
    let cast: Vec<(usize, &Person)> = people
        .iter()
        .enumerate()
        .filter(|(_, p)| p.kind == "actor")
        .collect();
    if facts.is_empty() && cast.is_empty() {
        return None;
    }
    let cast_class = if facts.is_empty() { "" } else { "mt-8" };
    let facts = (!facts.is_empty()).then(|| {
        html! {
            <dl id={format!("{id}-facts")} class="grid max-w-3xl grid-cols-[auto_1fr] gap-x-8 gap-y-2 text-sm">
                {fragments(facts)}
            </dl>
        }
    });
    let cast = (!cast.is_empty()).then(|| {
        html! {
            <div class={cast_class}>
                <h2 class="font-display text-xl">"Cast"</h2>
                <ul id={format!("{id}-cast")} class="mt-4 flex gap-5 overflow-x-auto pb-3">
                    {keyed(
                        cast,
                        |(index, _)| *index,
                        |(index, person)| html! {
                            <li id={format!("{id}-cast-{index}")} class="group w-28 shrink-0">
                                {headshot(item, person, index)}
                                <p class="mt-2 truncate text-center text-sm font-semibold" title={person.name.as_str()}>
                                    {person.name.as_str()}
                                </p>
                                {person.role.as_ref().map(|role| html! {
                                    <p class="truncate text-center text-xs text-muted" title={role}>{role}</p>
                                })}
                            </li>
                        },
                    )}
                </ul>
            </div>
        }
    });
    Some(html! {
        <section id={id} class="px-[clamp(16px,4vw,48px)] py-8">
            {facts}
            {cast}
        </section>
    })
}

fn slide(index: usize, slide: &HeroSlide) -> Rendered {
    let top = slide.entry.show.as_ref().unwrap_or(&slide.entry.item);
    let continuing = slide.kind == "continue";
    let eyebrow = match (continuing, &slide.library_name) {
        (true, _) => "Continue watching".to_string(),
        (false, Some(library)) => format!("New in {library}"),
        (false, None) => "New".to_string(),
    };
    let overview = top.overview.as_ref().map(|overview| {
        html! { <p class="mt-3 line-clamp-3 text-ink/85">{overview}</p> }
    });
    let play = play_path(&slide.entry.item).map(|to| {
        link_button(
            None,
            &to,
            Variant::Primary,
            html! {
                {icon("hero-play-solid", "size-4")}
                {if continuing { " Resume" } else { " Play" }}
            },
        )
    });
    let more = item_path(top).map(|to| link_button(None, &to, Variant::Ghost, "More info"));
    let class = if index == 0 {
        "absolute inset-0 transition-opacity duration-700 opacity-100"
    } else {
        "absolute inset-0 transition-opacity duration-700 pointer-events-none opacity-0"
    };
    html! {
        <div data-slide={index} class={class} aria-hidden={(index != 0).then_some("true")}>
            {artwork(top, "backdrop", WIDE, "absolute inset-0 size-full")}
            <div class="absolute inset-0 bg-gradient-to-t from-bg via-bg/60 to-transparent"></div>
            <div class="absolute inset-0 bg-gradient-to-r from-bg/80 to-transparent"></div>
            <div class="absolute bottom-16 left-0 max-w-2xl px-[clamp(16px,4vw,48px)]">
                <p class="text-xs font-semibold uppercase tracking-widest text-accent">{eyebrow}</p>
                <h2 class="mt-2 font-display text-4xl md:text-5xl">{top.title.as_str()}</h2>
                {overview}
                <div class="mt-5 flex gap-3">{play}{more}</div>
            </div>
        </div>
    }
}

/// The home page carousel. The `Hero` hook (assets/js/hooks/hero.js) does the switching.
pub fn hero_carousel(slides: &[HeroSlide]) -> Rendered {
    let dots = (slides.len() > 1).then(|| {
        let dots = slides
            .iter()
            .enumerate()
            .map(|(index, slide)| {
                let top = slide.entry.show.as_ref().unwrap_or(&slide.entry.item);
                html! {
                    <button
                        type="button"
                        data-dot={index}
                        class="h-1 w-8 cursor-pointer overflow-hidden bg-white/25"
                        aria-label={format!("Show {}", top.title)}
                    >
                        <span class="block h-full origin-left scale-x-0 bg-accent"></span>
                    </button>
                }
            })
            .collect();
        html! {
            <div class="absolute right-[clamp(16px,4vw,48px)] bottom-6 flex gap-2">
                {fragments(dots)}
            </div>
        }
    });
    html! {
        <section
            id="hero"
            phx-hook="Hero"
            class="group/hero relative -mt-16 h-[70vh] min-h-96 overflow-hidden"
            aria-roledescription="carousel"
            aria-label="Featured"
        >
            {fragments(slides.iter().enumerate().map(|(index, s)| slide(index, s)).collect())}
            {dots}
        </section>
    }
}

/// How big a menu's button is.
#[derive(Clone, Copy)]
pub enum MenuSize {
    Normal,
    Large,
}

/// A "⋯" button opening a small menu.
pub fn item_menu(id: &str, label: &str, actions: Vec<Action>, size: MenuSize) -> Rendered {
    let size = match size {
        MenuSize::Normal => "size-8",
        MenuSize::Large => "size-10",
    };
    let button = format!(
        "grid cursor-pointer place-items-center border border-line text-muted transition hover:border-accent hover:text-ink {size}"
    );
    html! {
        <div id={id} class="relative">
            {menu_parts(id, label, actions, &button, "hero-ellipsis-horizontal", "min-w-56")}
        </div>
    }
}

/// A hamburger button over a card's top right corner, shown on hover, on focus and on touch
/// screens. Its menu stays inside the card, so a scrolling row doesn't clip it.
fn card_menu(id: &str, label: &str, actions: Vec<Action>) -> Rendered {
    let button = "grid size-8 cursor-pointer place-items-center bg-black/70 text-ink opacity-0 transition hover:text-accent group-hover:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100";
    html! {
        <div id={id} class="absolute top-1.5 right-1.5">
            {menu_parts(id, label, actions, button, "hero-bars-3", "w-max")}
        </div>
    }
}

/// A menu's button and the list it opens.
fn menu_parts(
    id: &str,
    label: &str,
    actions: Vec<Action>,
    button: &str,
    glyph: &str,
    width: &str,
) -> Rendered {
    let menu = format!("#{id}-menu");
    let entries = actions
        .into_iter()
        .map(|action| {
            html! {
                <li role="none">
                    <button
                        type="button"
                        role="menuitem"
                        phx-click={Js::push(action.event).hide(&menu)}
                        class="block w-full cursor-pointer px-4 py-2 text-left text-sm transition hover:bg-line disabled:cursor-default disabled:opacity-40"
                    >
                        {action.label}
                    </button>
                </li>
            }
        })
        .collect();
    html! {
        <button
            type="button"
            aria-label={label}
            aria-haspopup="menu"
            phx-click={Js::new().toggle(&menu)}
            class={button}
        >
            {icon(glyph, "size-5")}
        </button>
        <ul
            id={format!("{id}-menu")}
            role="menu"
            phx-click-away={Js::new().hide(&menu)}
            class={format!("absolute right-0 z-30 mt-1 hidden border border-line bg-surface-2 py-1 shadow-xl shadow-black/50 {width}")}
        >
            {fragments(entries)}
        </ul>
    }
}

/// One episode in a show page's list. `next` marks the one the Play button plays.
pub fn episode_row(episode: &Item, show: &Item, next: bool) -> Rendered {
    let id = format!("episode-{}", episode.id);
    let number = episode
        .episode_number
        .map(|number| match episode.season_number {
            Some(0) => format!("Special {number}"),
            _ => format!("{number}."),
        });
    let (art_item, art_kind) = if episode.has_image("thumb") {
        (episode, "thumb")
    } else {
        (show, "backdrop")
    };
    let body_class = if played(episode) {
        "min-w-0 flex-1 opacity-60"
    } else {
        "min-w-0 flex-1"
    };
    let air_date = episode
        .air_date
        .map(|date| html! { <span>{date.format("%-d %b %Y").to_string()}</span> });
    let duration = episode
        .duration_ms
        .map(|ms| html! { <span>{format_duration(ms)}</span> });
    let watched = played(episode).then(|| html! { <span>"✓ Watched"</span> });
    let overview = episode
        .overview
        .as_ref()
        .map(|o| html! { <p class="mt-2 line-clamp-2 text-sm text-ink/80">{o}</p> });
    html! {
        <li id={id.as_str()} class="group relative flex gap-4 px-[clamp(16px,4vw,48px)] py-3 transition hover:bg-surface">
            <a
                href={format!("/watch/{}", episode.id)}
                data-phx-link="redirect"
                data-phx-link-state="push"
                class="relative aspect-video w-40 shrink-0 overflow-hidden bg-surface-2 sm:w-56"
                aria-label={format!("Play {} {}", episode_label(episode), episode.title)}
            >
                {artwork(art_item, art_kind, EPISODE_WIDTH, "size-full")}
                <span class="absolute inset-0 grid place-items-center bg-black/40 opacity-0 transition group-hover:opacity-100">
                    {icon("hero-play-solid", "size-8")}
                </span>
                {bottom_bar(progress(episode))}
            </a>
            <div class={body_class}>
                <h3 class="font-semibold">
                    {number.map(|number| html! { <span class="text-muted">{number}</span> })}
                    " "
                    {episode.title.as_str()}
                    " "
                    {next.then(|| tag(TagKind::Accent, "Up next"))}
                </h3>
                <p class="mt-0.5 flex gap-3 text-xs text-muted">{air_date}{duration}{watched}</p>
                {overview}
            </div>
            {item_menu(
                &format!("{id}-menu"),
                &format!("More actions for {}", episode.title),
                vec![watched_action(episode, "")],
                MenuSize::Normal,
            )}
        </li>
    }
}

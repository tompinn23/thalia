//! The home page: the banner, continue watching, the watchlist, and each library's newest
//! additions.

use futures::try_join;
use leptos::prelude::*;
use leptos_meta::Title;

use crate::api::{self, Role, Slide, SlideKind};
use crate::changes::use_changes;
use crate::components::{Icon, Notice, Size, Variant, button_class};
use crate::format::{item_path, library_path, play_path};
use crate::media::{ContinueRow, MediaRow, artwork};
use crate::pages::loaded;
use crate::shell::use_me;

const BACKDROP_WIDTH: u32 = 1920;

#[component]
pub fn HomePage() -> impl IntoView {
    let changes = use_changes();
    let me = use_me();
    let data = LocalResource::new(move || {
        changes.track();
        async { try_join!(api::home(), api::watchlist()) }
    });
    // Out here, so that reading the page again doesn't turn the banner back.
    let slide = RwSignal::new(0);
    let page = loaded(
        "/".to_string(),
        data,
        "No such page",
        move |(home, watchlist)| {
            if home.libraries.is_empty() {
                let add = move || {
                    me.get().is_some_and(|me| me.role == Role::Admin).then(|| {
                        view! {
                            <a href="/admin" class=button_class(Variant::Primary, Size::Md)>
                                "Add a library"
                            </a>
                        }
                    })
                };
                return view! { <Notice id="no-libraries" title="No libraries yet">{add}</Notice> }
                    .into_any();
            }
            let hero = (!home.hero.is_empty())
                .then(|| view! { <Carousel slides=home.hero.clone() current=slide /> });
            let continuing = (!home.continue_watching.is_empty())
                .then(|| view! { <ContinueRow entries=home.continue_watching.clone() /> });
            let watchlist = (!watchlist.is_empty()).then(|| {
                view! {
                    <MediaRow
                        id="watchlist-row"
                        section="watchlist-row"
                        title="Watchlist".to_string()
                        items=watchlist
                    />
                }
            });
            let libraries = home
                .libraries
                .into_iter()
                .map(|library| {
                    view! {
                        <MediaRow
                            id=format!("library-row-{}", library.id)
                            section="library-row"
                            title=format!("Recently added in {}", library.name)
                            items=library.recent
                            see_all=library_path(library.id)
                        />
                    }
                })
                .collect_view();
            view! {
                {hero}
                {continuing}
                {watchlist}
                {libraries}
            }
            .into_any()
        },
    );
    view! {
        <Title text="Home" />
        {page}
    }
}

/// Shows one slide at a time. The current dot's fill is a CSS animation, and when it ends the
/// next slide comes; hovering pauses the animation, and with it the rotation.
#[component]
fn Carousel(slides: Vec<Slide>, current: RwSignal<usize>) -> impl IntoView {
    let count = slides.len();
    if current.get_untracked() >= count {
        current.set(0);
    }
    let paused = RwSignal::new(false);
    let dots = (count > 1).then(|| {
        let dots = slides
            .iter()
            .enumerate()
            .map(|(index, slide)| {
                let fill = move || {
                    let state = match index.cmp(&current.get()) {
                        std::cmp::Ordering::Less => "scale-x-100",
                        std::cmp::Ordering::Equal => "scale-x-0 animate-countdown",
                        std::cmp::Ordering::Greater => "scale-x-0",
                    };
                    format!("block h-full origin-left bg-accent {state}")
                };
                let top = slide.entry.show.as_ref().unwrap_or(&slide.entry.item);
                view! {
                    <button
                        type="button"
                        data-dot=index
                        class="h-1 w-8 cursor-pointer overflow-hidden bg-white/25"
                        aria-label=format!("Show {}", top.title)
                        on:click=move |_| current.set(index)
                    >
                        <span
                            class=fill
                            style:animation-play-state=move || {
                                if paused.get() { "paused" } else { "running" }
                            }
                            on:animationend=move |_| current.update(|n| *n = (*n + 1) % count)
                        ></span>
                    </button>
                }
            })
            .collect_view();
        view! { <div class="absolute right-[clamp(16px,4vw,48px)] bottom-6 flex gap-2">{dots}</div> }
    });
    let slides = slides
        .into_iter()
        .enumerate()
        .map(|(index, slide)| {
            let shown = Memo::new(move |_| current.get() == index);
            view! { <SlideView index slide shown /> }
        })
        .collect_view();
    view! {
        <section
            id="hero"
            class="group/hero relative -mt-16 h-[70vh] min-h-96 overflow-hidden"
            aria-roledescription="carousel"
            aria-label="Featured"
            on:mouseenter=move |_| paused.set(true)
            on:mouseleave=move |_| paused.set(false)
        >
            {slides}
            {dots}
        </section>
    }
}

#[component]
fn SlideView(index: usize, slide: Slide, shown: Memo<bool>) -> impl IntoView {
    let Slide {
        kind,
        entry,
        library_name,
    } = slide;
    let top = entry.show.as_ref().unwrap_or(&entry.item);
    let eyebrow = match (kind, library_name) {
        (SlideKind::Continue, _) => "Continue watching".to_string(),
        (SlideKind::New, Some(library)) => format!("New in {library}"),
        (SlideKind::New, None) => "New".to_string(),
    };
    let play_label = match kind {
        SlideKind::Continue => " Resume",
        SlideKind::New => " Play",
    };
    let class = move || {
        let state = if shown.get() {
            "opacity-100"
        } else {
            "pointer-events-none opacity-0"
        };
        format!("absolute inset-0 transition-opacity duration-700 {state}")
    };
    view! {
        <div data-slide=index class=class aria-hidden=move || (!shown.get()).then_some("true") inert=move || !shown.get()>
            {artwork(top, "backdrop", BACKDROP_WIDTH, "absolute inset-0 size-full")}
            <div class="absolute inset-0 bg-gradient-to-t from-bg via-bg/60 to-transparent"></div>
            <div class="absolute inset-0 bg-gradient-to-r from-bg/80 to-transparent"></div>
            <div class="absolute bottom-16 left-0 max-w-2xl px-[clamp(16px,4vw,48px)]">
                <p class="text-xs font-semibold uppercase tracking-widest text-accent">{eyebrow}</p>
                <h2 class="mt-2 font-display text-4xl md:text-5xl">{top.title.clone()}</h2>
                {top
                    .overview
                    .clone()
                    .map(|text| view! { <p class="mt-3 line-clamp-3 text-ink/85">{text}</p> })}
                <div class="mt-5 flex gap-3">
                    <a href=play_path(&entry.item) class=button_class(Variant::Primary, Size::Md)>
                        <Icon name="hero-play-solid" class="size-4" />
                        {play_label}
                    </a>
                    <a href=item_path(top) class=button_class(Variant::Ghost, Size::Md)>
                        "More info"
                    </a>
                </div>
            </div>
        </div>
    }
}

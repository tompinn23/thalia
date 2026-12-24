//! Library health: per library, how many titles need attention in each category. A count opens
//! the list of its problems.

use leptos::prelude::*;

use super::{Admin, LIST_CLASS, cards, ghost, live};
use crate::api::ItemType;
use crate::api::admin::{self, HealthCategory, HealthCount, HealthSummary, Problem};
use crate::components::{Card, Nothing, Section, Size};
use crate::flash::use_flash;
use crate::format::{display_path, show_path, watch_path};

const PAGE: usize = 50;

/// (label, what it means)
fn describe(category: HealthCategory) -> (&'static str, &'static str) {
    match category {
        HealthCategory::Unmatched => ("Unmatched", "No provider ID"),
        HealthCategory::MissingFiles => ("Missing files", "Not on disk"),
        HealthCategory::NoArtwork => ("No artwork", "No poster"),
        HealthCategory::Duplicates => ("Duplicates", "Same title twice"),
        HealthCategory::ProbeFailed => ("Unreadable", "Failed probing"),
        HealthCategory::TrickplayFailed => ("Trickplay failed", "No thumbnails"),
    }
}

#[component]
pub fn HealthPage() -> impl IntoView {
    let page = live(None, admin::health, |live| {
        let none = move || {
            live.data
                .with(Vec::is_empty)
                .then(|| view! { <Nothing id="no-health" text="No libraries." /> })
        };
        let list = cards(
            live.data,
            |summary: &HealthSummary| summary.library_id,
            |id, summary| view! { <LibraryHealth id summary /> }.into_any(),
        );
        view! {
            {none}
            {list}
        }
        .into_any()
    });
    view! {
        <Admin title="Health">
            <Section id="health" title="Library health">
                {page}
            </Section>
        </Admin>
    }
}

fn problem_path(problem: &Problem) -> Option<String> {
    let id = problem.item_id?;
    match problem.item_type? {
        ItemType::Movie => Some(format!("/movies/{id}")),
        ItemType::Show => Some(show_path(id)),
        ItemType::Episode => Some(watch_path(id)),
        ItemType::Season => None,
    }
}

fn problem_row(problem: Problem) -> impl IntoView {
    let title = match problem_path(&problem) {
        Some(path) => view! {
            <a href=path class="font-semibold hover:text-accent">
                {problem.title}
            </a>
        }
        .into_any(),
        None => view! { <span class="font-semibold">{problem.title}</span> }.into_any(),
    };
    let place = problem
        .path
        .as_deref()
        .map(display_path)
        .or(problem.subtitle)
        .map(|place| view! { <p class="truncate font-mono text-xs text-muted">{place}</p> });
    view! {
        <li class="flex flex-wrap justify-between gap-2 px-3 py-2 text-sm">
            <div class="min-w-0">{title} {place}</div>
            {problem
                .detail
                .map(|detail| view! { <span class="text-xs text-muted">{detail}</span> })}
        </li>
    }
}

#[component]
fn LibraryHealth(id: i64, summary: Memo<HealthSummary>) -> impl IntoView {
    let flash = use_flash();
    let open = RwSignal::new(None::<HealthCategory>);
    let problems = RwSignal::new(Vec::<Problem>::new());
    let total = RwSignal::new(0_usize);
    let load = Action::new_local(move |category: &HealthCategory| {
        let category = *category;
        let offset = problems.with_untracked(Vec::len);
        async move {
            match admin::problems(id, category, offset, PAGE).await {
                // Another one may have been opened since.
                Ok(page) if open.try_get_untracked() == Some(Some(category)) => {
                    problems.update(|shown| {
                        shown.truncate(offset);
                        shown.extend(page.items);
                    });
                    total.set(page.total);
                }
                Ok(_) => {}
                Err(error) => flash.error(&error),
            }
        }
    });
    let toggle = move |category: HealthCategory| {
        problems.set(vec![]);
        total.set(0);
        if open.get_untracked() == Some(category) {
            open.set(None);
        } else {
            open.set(Some(category));
            load.dispatch(category);
        }
    };

    let attention = move || {
        let count: usize = summary.with(|s| s.counts.iter().map(|c| c.count).sum());
        match count {
            0 => "Nothing needs attention".to_string(),
            n => format!("{n} to look at"),
        }
    };
    let counts = move || {
        summary
            .with(|s| s.counts.clone())
            .into_iter()
            .map(|HealthCount { category, count }| {
                let (label, hint) = describe(category);
                let class = move || {
                    let state = if open.get() == Some(category) {
                        "border-accent bg-surface-2"
                    } else {
                        "border-line hover:border-accent"
                    };
                    format!(
                        "cursor-pointer border p-3 text-left transition disabled:cursor-default disabled:opacity-40 {state}"
                    )
                };
                view! {
                    <button
                        id=format!("health-{id}-{}", category.id())
                        type="button"
                        disabled=count == 0
                        title=hint
                        aria-expanded=move || (open.get() == Some(category)).to_string()
                        class=class
                        on:click=move |_| toggle(category)
                    >
                        <span class="block font-display text-2xl">{count}</span>
                        <span class="text-xs text-muted">{label}</span>
                    </button>
                }
            })
            .collect_view()
    };
    let list = move || {
        let shown = problems.get();
        if shown.is_empty() {
            return None;
        }
        let left = total.get().saturating_sub(shown.len());
        let more = open.get().filter(|_| left > 0).map(|category| {
            view! {
                <button
                    id=format!("health-{id}-more")
                    class=format!("mt-2 {}", ghost(Size::Md))
                    disabled=load.pending()
                    on:click=move |_| {
                        load.dispatch(category);
                    }
                >
                    {format!("Show more ({left} left)")}
                </button>
            }
        });
        Some(view! {
            <div class="mt-4">
                <ul id=format!("health-{id}-problems") class=LIST_CLASS>
                    {shown.into_iter().map(problem_row).collect_view()}
                </ul>
                {more}
            </div>
        })
    };
    view! {
        <Card id=format!("health-{id}")>
            <header class="flex flex-wrap items-baseline justify-between gap-2">
                <h3 class="text-lg font-semibold">{move || summary.with(|s| s.name.clone())}</h3>
                <p class="text-sm text-muted">{attention}</p>
            </header>
            <div class="mt-4 grid grid-cols-2 gap-2 sm:grid-cols-3">{counts}</div>
            {list}
        </Card>
    }
}

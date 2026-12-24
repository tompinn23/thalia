//! What the server is doing in the background.

use std::time::Duration;

use futures::try_join;
use leptos::prelude::*;

use super::{Actor, Admin, ghost, live, use_actor};
use crate::api::admin::{self, Failure, QueuedFile, Scan, ScanStatus, SegmentPhase, Tasks};
use crate::api::{self, Library};
use crate::components::{Nothing, ProgressBar, Section, Size, confirm};
use crate::format::since;

const EVERY: Duration = Duration::from_secs(3);
const WAITING_SHOWN: usize = 5;

#[component]
pub fn TasksPage() -> impl IntoView {
    let load = || async { try_join!(admin::tasks(), api::libraries()) };
    let page = live(Some(EVERY), load, |live| {
        let actor = use_actor(live.reload);
        (move || {
            let (tasks, libraries) = live.data.get();
            let cards = cards(&tasks, &libraries, actor);
            if cards.is_empty() {
                return view! { <Nothing id="tasks-idle" text="Nothing running." /> }.into_any();
            }
            cards
                .into_iter()
                .map(|card| view! { <Task card /> })
                .collect_view()
                .into_any()
        })
        .into_any()
    });
    view! {
        <Admin title="Tasks">
            <Section id="tasks" title="Tasks">
                {page}
            </Section>
        </Admin>
    }
}

enum Bar {
    None,
    Unknown,
    At(f64),
}

fn bar(done: i64, total: i64) -> Bar {
    if total > 0 {
        Bar::At(done as f64 / total as f64)
    } else {
        Bar::Unknown
    }
}

/// One background task: what it is, how far, and what went wrong.
struct TaskCard {
    kind: &'static str,
    title: String,
    meta: Option<String>,
    bar: Bar,
    error: Option<String>,
    action: Option<AnyView>,
    body: Option<AnyView>,
}

impl TaskCard {
    fn new(kind: &'static str, title: String) -> Self {
        TaskCard {
            kind,
            title,
            meta: None,
            bar: Bar::None,
            error: None,
            action: None,
            body: None,
        }
    }
}

#[component]
fn Task(card: TaskCard) -> impl IntoView {
    let bar = match card.bar {
        Bar::None => None,
        Bar::Unknown => Some(view! { <ProgressBar value=None class="mt-3" /> }),
        Bar::At(value) => Some(view! { <ProgressBar value=value class="mt-3" /> }),
    };
    view! {
        <article class="border border-line bg-surface p-4">
            <header class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
                <span class="text-xs font-semibold uppercase tracking-wide text-accent">
                    {card.kind}
                </span>
                <h3 class="font-semibold">{card.title}</h3>
                {card
                    .meta
                    .map(|meta| view! { <span class="ml-auto text-sm text-muted">{meta}</span> })}
                {card.action}
            </header>
            {bar}
            {card.body}
            {card.error.map(|error| view! { <p class="mt-2 text-sm text-danger">{error}</p> })}
        </article>
    }
}

fn scan_card(scan: &Scan, title: String) -> TaskCard {
    let done = scan.files_added + scan.files_updated + scan.files_unchanged + scan.files_failed;
    let waiting = scan.status == ScanStatus::Queued;
    let meta = if waiting {
        format!("Waiting · queued {}", since(&scan.queued_at))
    } else if scan.files_found == 0 {
        "Looking for files…".to_string()
    } else if scan.keyframes_total > 0 {
        // Reading keyframes comes last, once the files are in.
        format!(
            "Keyframes · {} of {} files",
            scan.keyframes_done, scan.keyframes_total
        )
    } else {
        format!("{done} of {} files", scan.files_found)
    };
    TaskCard {
        meta: Some(meta),
        bar: if waiting {
            Bar::Unknown
        } else if scan.keyframes_total > 0 {
            bar(scan.keyframes_done, scan.keyframes_total)
        } else {
            bar(done, scan.files_found)
        },
        ..TaskCard::new("Scan", title)
    }
}

fn file_name(file: &QueuedFile) -> impl IntoView + use<> {
    let subtitle = file
        .subtitle
        .as_ref()
        .map(|s| view! { <span class="text-muted">{format!(" · {s}")}</span> });
    view! { <span>{file.title.clone()} {subtitle}</span> }
}

fn trickplay_card(tasks: &Tasks, actor: Actor) -> Option<TaskCard> {
    let trickplay = &tasks.trickplay;
    if !trickplay.enabled || (trickplay.running.is_empty() && trickplay.queued == 0) {
        return None;
    }
    let running = trickplay
        .running
        .iter()
        .map(|run| {
            let value = (run.total > 0).then(|| run.done as f64 / run.total as f64);
            let percent = value.map(|v| format!("{}%", (v * 100.0).floor()));
            view! {
                <li class="text-sm">
                    <div class="flex justify-between gap-2">
                        {file_name(&run.file)} <span class="text-muted">{percent}</span>
                    </div>
                    <ProgressBar value class="mt-1" />
                </li>
            }
        })
        .collect_view();
    let waiting: Vec<_> = trickplay.next.iter().take(WAITING_SHOWN).collect();
    let more = trickplay.queued.saturating_sub(waiting.len());
    let waiting = waiting
        .into_iter()
        .map(|file| view! { <li>{file_name(file)}</li> })
        .collect_view();
    let more = (more > 0).then(|| view! { <li>{format!("and {more} more")}</li> });
    let queued = trickplay.queued;
    let clear = move |_| {
        if confirm(&format!("Drop {queued} waiting?")) {
            actor.run(admin::clear_trickplay(), move |dropped| {
                actor.flash.info(format!("Dropped {dropped}."));
            });
        }
    };
    let title = format!(
        "{} of {} files",
        trickplay.batch_done, trickplay.batch_total
    );
    Some(TaskCard {
        bar: bar(trickplay.batch_done, trickplay.batch_total),
        action: Some(
            view! {
                <button id="clear-trickplay" class=ghost(Size::Sm) on:click=clear>
                    "Clear queue"
                </button>
            }
            .into_any(),
        ),
        body: Some(
            view! {
                <ul class="mt-3 space-y-2">{running}</ul>
                <ul class="mt-3 text-sm text-muted">{waiting} {more}</ul>
            }
            .into_any(),
        ),
        ..TaskCard::new("Trickplay", title)
    })
}

fn cards(tasks: &Tasks, libraries: &[Library], actor: Actor) -> Vec<TaskCard> {
    let name = |id: i64| {
        libraries
            .iter()
            .find(|library| library.id == id)
            .map_or_else(|| format!("Library {id}"), |library| library.name.clone())
    };
    let failure = |kind, failure: &Failure| TaskCard {
        meta: Some(since(&failure.at)),
        error: Some(failure.message.clone()),
        ..TaskCard::new(kind, name(failure.library_id))
    };
    let segments = &tasks.segments;

    let mut cards: Vec<TaskCard> = tasks
        .scans
        .iter()
        .map(|scan| scan_card(scan, name(scan.library_id)))
        .collect();
    cards.extend(tasks.metadata.running.iter().map(|run| TaskCard {
        meta: Some(match run.total {
            0 => "Starting…".to_string(),
            total => format!("{} of {total} titles", run.done),
        }),
        bar: bar(run.done, run.total),
        ..TaskCard::new("Metadata refresh", name(run.library_id))
    }));
    cards.extend(segments.running.iter().map(|run| {
        let (phase, unit) = match run.phase {
            SegmentPhase::Chapters => ("Chapters", "files"),
            SegmentPhase::Fingerprints => ("Fingerprints", "seasons"),
        };
        TaskCard {
            meta: Some(match run.total {
                0 => format!("{phase}…"),
                total => format!("{phase} · {} of {total} {unit}", run.done),
            }),
            bar: bar(run.done, run.total),
            body: run.current.clone().map(|current| {
                view! { <p class="mt-2 text-sm text-muted">{current}</p> }.into_any()
            }),
            ..TaskCard::new("Intros and credits", name(run.library_id))
        }
    }));
    cards.extend(segments.queued.iter().map(|id| TaskCard {
        meta: Some("Waiting".to_string()),
        ..TaskCard::new("Intros and credits", name(*id))
    }));
    cards.extend(trickplay_card(tasks, actor));
    cards.extend(tasks.timers.iter().map(|timer| TaskCard {
        meta: Some(format!("next {}", since(&timer.next_scan_at))),
        ..TaskCard::new("Scheduled scan", name(timer.library_id))
    }));
    let refreshes = tasks.metadata.failed.iter();
    cards.extend(refreshes.map(|f| failure("Metadata refresh failed", f)));
    let detections = segments.failed.iter();
    cards.extend(detections.map(|f| failure("Intros and credits failed", f)));
    cards.extend(tasks.trickplay.failed.iter().map(|failed| {
        let title = match &failed.file.subtitle {
            Some(subtitle) => format!("{} · {subtitle}", failed.file.title),
            None => failed.file.title.clone(),
        };
        TaskCard {
            meta: Some(since(&failed.at)),
            error: Some(failed.message.clone()),
            ..TaskCard::new("Trickplay failed", title)
        }
    }));
    cards
}

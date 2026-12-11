//! What the server is doing in the background, reloaded every few seconds.

use std::time::Duration;

use lv::{Event, Rendered, ViewResult, html};

use super::{admin, ghost};
use crate::db::models::Scan;
use crate::error::ApiError;
use crate::media::Library;
use crate::tasks::Overview;
use crate::web::ui::components::{Size, empty, fragments, meta, progress_bar, section};
use crate::web::ui::helpers::ago;
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const WAITING_SHOWN: usize = 5;

#[derive(Event)]
pub enum TasksEvent {
    ClearTrickplay,
}

pub struct Tasks {
    overview: Overview,
    libraries: Vec<Library>,
}

/// One background task: what it is, how far, and what went wrong.
#[derive(Default)]
struct TaskCard {
    kind: &'static str,
    title: String,
    meta: Option<String>,
    /// None for no bar; Some(None) for an indeterminate one.
    bar: Option<Option<f64>>,
    error: Option<String>,
    action: Option<Rendered>,
    body: Option<Rendered>,
}

impl TaskCard {
    fn render(self) -> Rendered {
        let side = self
            .meta
            .map(|meta| html! { <span class="ml-auto text-sm text-muted">{meta}</span> });
        let bar = self.bar.map(|value| progress_bar(value, "mt-3"));
        let error = self
            .error
            .map(|error| html! { <p class="mt-2 text-sm text-danger">{error}</p> });
        html! {
            <article class="border border-line bg-surface p-4">
                <header class="flex flex-wrap items-baseline gap-x-3 gap-y-1">
                    <span class="text-xs font-semibold uppercase tracking-wide text-accent">{self.kind}</span>
                    <h3 class="font-semibold">{self.title}</h3>
                    {side}
                    {self.action}
                </header>
                {bar}
                {self.body}
                {error}
            </article>
        }
    }
}

fn fraction(done: f64, total: f64) -> Option<f64> {
    (total > 0.0).then(|| done / total)
}

fn scan_card(scan: &Scan, title: String) -> TaskCard {
    let processed =
        scan.files_added + scan.files_updated + scan.files_unchanged + scan.files_failed;
    let detail = if scan.status == "queued" {
        format!("Waiting · queued {}", ago(scan.queued_at.0))
    } else if scan.files_found == 0 {
        "Looking for files…".to_string()
    } else {
        format!("{processed} of {} files", scan.files_found)
    };
    TaskCard {
        kind: "Scan",
        title,
        meta: Some(detail),
        bar: Some(
            (scan.status == "running")
                .then(|| fraction(processed as f64, scan.files_found as f64))
                .flatten(),
        ),
        ..Default::default()
    }
}

impl Tasks {
    async fn fetch(cx: &Cx<'_>) -> ViewResult<Self> {
        Ok(Tasks {
            overview: cx.app.tasks.overview().await.map_err(ApiError::from)?,
            libraries: cx.app.media.list_libraries().await?,
        })
    }

    fn library_name(&self, id: i64) -> String {
        self.libraries
            .iter()
            .find(|library| library.id == id)
            .map_or_else(|| format!("Library {id}"), |library| library.name.clone())
    }

    fn trickplay_card(&self) -> Option<TaskCard> {
        let trickplay = &self.overview.trickplay;
        let busy = trickplay.enabled && (!trickplay.running.is_empty() || trickplay.queued > 0);
        if !busy {
            return None;
        }
        let name = |title: &str, subtitle: &Option<String>| {
            let subtitle = subtitle
                .as_ref()
                .map(|s| html! { <span class="text-muted">{format!(" · {s}")}</span> });
            html! { <span>{title} {subtitle}</span> }
        };
        let running = trickplay
            .running
            .iter()
            .map(|running| {
                let value = fraction(running.done as f64, running.total as f64);
                let percent = value.map(|v| format!("{}%", (v * 100.0).floor()));
                html! {
                    <li class="text-sm">
                        <div class="flex justify-between gap-2">
                            {name(&running.file.title, &running.file.subtitle)}
                            <span class="text-muted">{percent}</span>
                        </div>
                        {progress_bar(value, "mt-1")}
                    </li>
                }
            })
            .collect();
        let waiting: Vec<_> = trickplay.next.iter().take(WAITING_SHOWN).collect();
        let more = trickplay.queued.saturating_sub(waiting.len());
        let waiting = waiting
            .into_iter()
            .map(|file| html! { <li>{name(&file.title, &file.subtitle)}</li> })
            .chain((more > 0).then(|| html! { <li>{format!("and {more} more")}</li> }))
            .collect();
        let clear = html! {
            <button
                id="clear-trickplay"
                class={ghost(Size::Sm)}
                phx-click={TasksEvent::ClearTrickplay}
                data-confirm={format!("Drop {} waiting?", trickplay.queued)}
            >
                "Clear queue"
            </button>
        };
        Some(TaskCard {
            kind: "Trickplay",
            title: format!(
                "{} of {} files",
                trickplay.batch_done, trickplay.batch_total
            ),
            bar: Some(fraction(
                trickplay.batch_done as f64,
                trickplay.batch_total as f64,
            )),
            action: Some(clear),
            body: Some(html! {
                <ul class="mt-3 space-y-2">{fragments(running)}</ul>
                <ul class="mt-3 text-sm text-muted">{fragments(waiting)}</ul>
            }),
            ..Default::default()
        })
    }

    fn cards(&self) -> Vec<TaskCard> {
        let overview = &self.overview;
        let segments = &overview.segments;
        let failure = |kind, library_id, message: &str, at| TaskCard {
            kind,
            title: self.library_name(library_id),
            meta: Some(ago(at)),
            error: Some(message.to_string()),
            ..Default::default()
        };

        let mut cards: Vec<TaskCard> = overview
            .scans
            .iter()
            .map(|scan| scan_card(scan, self.library_name(scan.library_id)))
            .collect();
        cards.extend(overview.metadata.running.iter().map(|refresh| TaskCard {
            kind: "Metadata refresh",
            title: self.library_name(refresh.library_id),
            meta: Some(if refresh.total == 0 {
                "Starting…".to_string()
            } else {
                format!("{} of {} titles", refresh.done, refresh.total)
            }),
            bar: Some(fraction(refresh.done as f64, refresh.total as f64)),
            ..Default::default()
        }));
        cards.extend(segments.running.iter().map(|running| {
            let (name, unit) = if running.phase == "chapters" {
                ("Chapters", "files")
            } else {
                ("Fingerprints", "seasons")
            };
            TaskCard {
                kind: "Intros and credits",
                title: self.library_name(running.library_id),
                meta: Some(if running.total > 0 {
                    format!("{name} · {} of {} {unit}", running.done, running.total)
                } else {
                    format!("{name}…")
                }),
                bar: Some(fraction(running.done as f64, running.total as f64)),
                body: running.current.as_ref().map(|current| {
                    html! { <div class="mt-2">{meta(current.as_str())}</div> }
                }),
                ..Default::default()
            }
        }));
        cards.extend(segments.queued.iter().map(|id| TaskCard {
            kind: "Intros and credits",
            title: self.library_name(*id),
            meta: Some("Waiting".to_string()),
            ..Default::default()
        }));
        cards.extend(self.trickplay_card());
        cards.extend(overview.timers.iter().map(|timer| TaskCard {
            kind: "Scheduled scan",
            title: self.library_name(timer.library_id),
            meta: Some(format!("next {}", next_scan(&timer.next_scan_at))),
            ..Default::default()
        }));
        cards.extend(
            overview
                .metadata
                .failed
                .iter()
                .map(|f| failure("Metadata refresh failed", f.library_id, &f.message, f.at.0)),
        );
        cards.extend(segments.failed.iter().map(|f| {
            failure(
                "Intros and credits failed",
                f.library_id,
                &f.message,
                f.at.0,
            )
        }));
        cards.extend(overview.trickplay.failed.iter().map(|failed| TaskCard {
            kind: "Trickplay failed",
            title: match &failed.file.subtitle {
                Some(subtitle) => format!("{} · {subtitle}", failed.file.title),
                None => failed.file.title.clone(),
            },
            meta: Some(ago(failed.at.0)),
            error: Some(failed.message.clone()),
            ..Default::default()
        }));
        cards
    }
}

/// A timer's time, which the overview gives as ISO 8601 text.
fn next_scan(at: &str) -> String {
    let parsed = chrono::DateTime::parse_from_rfc3339(at)
        .map(|at| at.to_utc())
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%dT%H:%M:%S%.f").map(|at| at.and_utc())
        });
    parsed.map_or_else(|_| at.to_string(), ago)
}

impl Page for Tasks {
    type Params = ();
    type Event = TasksEvent;
    const ACCESS: Access = Access::Admin;
    const REFRESH: Option<Duration> = Some(Duration::from_secs(3));

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Tasks::fetch(cx).await?))
    }

    async fn handle(self, cx: &mut Cx<'_>, event: TasksEvent) -> ViewResult<(Self, Go)> {
        let TasksEvent::ClearTrickplay = event;
        let dropped = cx.app.tasks.clear_trickplay_queue();
        cx.flash.info(format!("Dropped {dropped}."));
        Ok((Tasks::fetch(cx).await?, Go::Stay))
    }

    async fn reload(self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        Tasks::fetch(cx).await
    }

    fn title(&self) -> String {
        "Tasks".into()
    }

    fn path(&self) -> String {
        "/admin/tasks".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let cards = self.cards();
        let idle = cards
            .is_empty()
            .then(|| empty("tasks-idle", "Nothing running."));
        let cards = fragments(cards.into_iter().map(TaskCard::render).collect());
        let content = html! { {cards} {idle} };
        admin(section("tasks", "Tasks", None, content))
    }
}

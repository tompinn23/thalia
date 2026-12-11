//! The server's log, newest first, at a chosen level or above. Reloads every few seconds.

use std::time::Duration;

use lv::{Event, Rendered, ViewResult, html};
use serde::{Deserialize, Serialize};

use super::admin;
use crate::logs::{self, Event as LogEvent};
use crate::web::ui::components::{choice, fragments, section, select};
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

const SHOWN: usize = 500;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Info,
    Warning,
    Error,
}

impl Level {
    fn as_str(self) -> &'static str {
        match self {
            Level::Info => "info",
            Level::Warning => "warning",
            Level::Error => "error",
        }
    }
}

#[derive(Deserialize)]
pub struct Filter {
    level: Level,
}

#[derive(Event)]
pub enum LogsEvent {
    #[event(form)]
    Filter(Filter),
}

pub struct Logs {
    level: Level,
    events: Vec<LogEvent>,
}

fn fetch(cx: &Cx<'_>, level: Level) -> Logs {
    let dir = cx.app.config.data_dir.join("logs");
    Logs {
        level,
        events: logs::recent(&dir, level.as_str(), SHOWN),
    }
}

fn row(event: &LogEvent) -> Rendered {
    let colour = match event.level.as_str() {
        "warning" => "w-16 text-accent",
        "error" => "w-16 text-danger",
        _ => "w-16",
    };
    html! {
        <li class="grid grid-cols-[auto_auto_1fr] gap-3 px-4 py-1.5">
            <time class="whitespace-nowrap text-muted">{event.at.format("%Y-%m-%d %H:%M:%S").to_string()}</time>
            <span class={colour}>{event.level.as_str()}</span>
            <span class="whitespace-pre-wrap break-all">{event.message.as_str()}</span>
        </li>
    }
}

impl Page for Logs {
    type Params = ();
    type Event = LogsEvent;
    const ACCESS: Access = Access::Admin;
    const REFRESH: Option<Duration> = Some(Duration::from_secs(3));

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(fetch(cx, Level::Info)))
    }

    async fn handle(self, cx: &mut Cx<'_>, event: LogsEvent) -> ViewResult<(Self, Go)> {
        let LogsEvent::Filter(filter) = event;
        Ok((fetch(cx, filter.level), Go::Stay))
    }

    async fn reload(self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        Ok(fetch(cx, self.level))
    }

    fn title(&self) -> String {
        "Logs".into()
    }

    fn path(&self) -> String {
        "/admin/logs".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let levels = [
            choice("Info and above", "info"),
            choice("Warnings and errors", "warning"),
            choice("Errors", "error"),
        ];
        let filter = html! {
            <form id="log-filter" phx-change={LogsEvent::FILTER}>
                {select("filter_level", "level", None, &levels, self.level.as_str(), None)}
            </form>
        };
        let none = self.events.is_empty().then(|| {
            html! { <li id="log-events-empty" class="px-4 py-8 text-center text-muted">"Nothing logged."</li> }
        });
        let rows = fragments(self.events.iter().map(row).collect());
        let list = html! {
            <div class="overflow-x-auto border border-line bg-surface">
                <ol id="log-events" class="divide-y divide-line font-mono text-xs">{none} {rows}</ol>
            </div>
        };
        admin(section("logs", "Logs", Some(filter), list))
    }
}

//! The server's log, newest first, at a chosen level or above.

use std::time::Duration;

use leptos::prelude::*;

use super::{Admin, live};
use crate::api::admin::{self, LogEvent, LogLevel};
use crate::components::{FIELD_CLASS, Section};
use crate::format::local_time;

const EVERY: Duration = Duration::from_secs(3);

const LEVELS: [(&str, LogLevel); 3] = [
    ("Info and above", LogLevel::Info),
    ("Warnings and errors", LogLevel::Warning),
    ("Errors", LogLevel::Error),
];

#[component]
pub fn LogsPage() -> impl IntoView {
    let level = RwSignal::new(LogLevel::Info);
    let options = LEVELS
        .iter()
        .map(|(label, level)| view! { <option value=level.as_str()>{*label}</option> })
        .collect_view();
    let filter = view! {
        <select
            id="log-level"
            aria-label="Level"
            class=FIELD_CLASS
            on:change=move |event| {
                let chosen = event_target_value(&event);
                if let Some((_, new)) = LEVELS.iter().find(|(_, l)| l.as_str() == chosen) {
                    level.set(*new);
                }
            }
        >
            {options}
        </select>
    };
    // Another level is another list.
    let list = move || {
        let level = level.get();
        live(
            Some(EVERY),
            move || admin::logs(level),
            |live| (move || lines(live.data.get())).into_any(),
        )
    };
    view! {
        <Admin title="Logs">
            <Section id="logs" title="Logs" actions=filter.into_any()>
                {list}
            </Section>
        </Admin>
    }
}

fn lines(events: Vec<LogEvent>) -> impl IntoView {
    let none = events.is_empty().then(|| {
        view! {
            <li id="log-events-empty" class="px-4 py-8 text-center text-muted">
                "Nothing logged."
            </li>
        }
    });
    let rows = events
        .into_iter()
        .map(|event| {
            let colour = match event.level.as_str() {
                "info" | "notice" => "w-16",
                "warning" => "w-16 text-accent",
                _ => "w-16 text-danger",
            };
            view! {
                <li class="grid grid-cols-[auto_auto_1fr] gap-3 px-4 py-1.5">
                    <time class="whitespace-nowrap text-muted">{local_time(&event.at)}</time>
                    <span class=colour>{event.level}</span>
                    <span class="whitespace-pre-wrap break-all">{event.message}</span>
                </li>
            }
        })
        .collect_view();
    view! {
        <div class="overflow-x-auto border border-line bg-surface">
            <ol id="log-events" class="divide-y divide-line font-mono text-xs">
                {none}
                {rows}
            </ol>
        </div>
    }
}

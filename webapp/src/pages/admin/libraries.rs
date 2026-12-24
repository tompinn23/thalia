//! Libraries: scan them, ask for their metadata again, see how scans went, manage folders,
//! timed scans and naming templates, rename and delete them, and add new ones.

use std::collections::HashSet;
use std::time::Duration;

use futures::future::try_join_all;
use futures::try_join;
use leptos::ev;
use leptos::html::Input;
use leptos::prelude::*;

use super::{
    Actor, AddButton, Admin, LIST_CLASS, Live, PANEL_CLASS, Table, cards, danger, ghost, live,
    primary, text_button, use_actor,
};
use crate::api::admin::{
    self, Automation, Failure, ManagedLibrary, Naming, NewLibrary, Scan, ScanStatus,
};
use crate::api::{ApiResult, LibraryType};
use crate::changes::use_changes;
use crate::components::{Card, FIELD_CLASS, Nothing, Section, Size, confirm};
use crate::flash::use_flash;
use crate::form::{Checkbox, Field, Select, Submitted};
use crate::format::{display_path, join, pluralize, since};

const EVERY: Duration = Duration::from_secs(3);

const SCAN_INTERVALS: &[(&str, &str)] = &[
    ("Only when I ask", ""),
    ("Every 15 minutes", "15"),
    ("Every hour", "60"),
    ("Every 6 hours", "360"),
    ("Every day", "1440"),
    ("Every week", "10080"),
];

const TYPES: &[(&str, &str)] = &[("TV shows", "shows"), ("Movies", "movies")];

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    library: ManagedLibrary,
    /// Newest first.
    scans: Vec<Scan>,
    titles: usize,
    refreshing: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Overview {
    entries: Vec<Entry>,
    /// Metadata refreshes that failed, newest first.
    failed: Vec<Failure>,
}

async fn load() -> ApiResult<Overview> {
    let (libraries, tasks) = try_join!(admin::managed_libraries(), admin::tasks())?;
    let refreshing: HashSet<i64> = tasks
        .metadata
        .running
        .iter()
        .map(|r| r.library_id)
        .collect();
    let entries = libraries.into_iter().map(|library| {
        let refreshing = refreshing.contains(&library.id);
        async move {
            let (scans, titles) =
                try_join!(admin::scans(library.id), admin::count_titles(library.id))?;
            Ok(Entry {
                library,
                scans,
                titles,
                refreshing,
            })
        }
    });
    Ok(Overview {
        entries: try_join_all(entries).await?,
        failed: tasks.metadata.failed,
    })
}

#[component]
pub fn LibrariesPage() -> impl IntoView {
    view! { <Admin title="Libraries">{live(Some(EVERY), load, |live| view! { <Libraries live /> }.into_any())}</Admin> }
}

/// Says how the refreshes that stopped since the last look went.
fn report_refreshes(overview: Signal<Overview>) {
    let flash = use_flash();
    Effect::new(move |before: Option<HashSet<i64>>| {
        let Overview { entries, failed } = overview.get();
        let running = entries
            .iter()
            .filter(|e| e.refreshing)
            .map(|e| e.library.id)
            .collect();
        for Entry { library, .. } in &entries {
            let was = before.as_ref().is_some_and(|b| b.contains(&library.id));
            if !was || HashSet::contains(&running, &library.id) {
                continue;
            }
            let name = &library.name;
            match failed.iter().find(|f| f.library_id == library.id) {
                Some(f) => flash.problem(format!("Refreshing {name} failed: {}", f.message)),
                None => flash.info(format!("Metadata of {name} refreshed.")),
            }
        }
        running
    });
}

#[component]
fn Libraries(live: Live<Overview>) -> impl IntoView {
    report_refreshes(live.data);
    let adding = RwSignal::new(false);
    let entries = Signal::derive(move || live.data.with(|o| o.entries.clone()));
    let actions = view! { <AddButton id="add-library" text="Add library" adding /> };
    let add = move || {
        adding
            .get()
            .then(|| view! { <AddLibrary adding reload=live.reload /> })
    };
    let none = move || {
        entries
            .with(Vec::is_empty)
            .then(|| view! { <Nothing id="no-libraries" text="No libraries yet." /> })
    };
    let list = cards(
        entries,
        |entry| entry.library.id,
        move |id, entry| view! { <LibraryCard id entry reload=live.reload /> }.into_any(),
    );
    view! {
        <Section id="libraries" title="Libraries" actions=actions.into_any()>
            {add}
            {none}
            {list}
        </Section>
    }
}

// ---- adding ----

/// (field, label, example), for each of a type's templates.
fn templates(library_type: LibraryType) -> &'static [(&'static str, &'static str, &'static str)] {
    match library_type {
        LibraryType::Shows => &[
            (
                "showFolder",
                "Show folder",
                "{Series TitleYear} {imdb-{ImdbId}}",
            ),
            ("seasonFolder", "Season folder", "Season {season:00}"),
            (
                "episode",
                "Episode file",
                "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle}",
            ),
        ],
        LibraryType::Movies => &[
            (
                "movieFolder",
                "Movie folder",
                "{Movie CleanTitle} ({Release Year})",
            ),
            (
                "movieFile",
                "Movie file",
                "{Movie CleanTitle} ({Release Year}) [{Quality Full}]",
            ),
        ],
    }
}

fn template<'a>(naming: &'a Naming, field: &str) -> &'a Option<String> {
    match field {
        "showFolder" => &naming.show_folder,
        "seasonFolder" => &naming.season_folder,
        "episode" => &naming.episode,
        "movieFolder" => &naming.movie_folder,
        _ => &naming.movie_file,
    }
}

#[component]
fn NamingFields(prefix: String, library_type: LibraryType, naming: Naming) -> impl IntoView {
    let fields = templates(library_type)
        .iter()
        .map(|(field, label, example)| {
            view! {
                <Field
                    id=format!("{prefix}-{field}")
                    name=*field
                    label=*label
                    placeholder=*example
                    value=template(&naming, field).clone().unwrap_or_default()
                />
            }
        })
        .collect_view();
    view! { <div class="font-mono text-sm">{fields}</div> }
}

fn naming_of(form: &Submitted) -> Naming {
    Naming {
        show_folder: form.filled("showFolder"),
        season_folder: form.filled("seasonFolder"),
        episode: form.filled("episode"),
        movie_folder: form.filled("movieFolder"),
        movie_file: form.filled("movieFile"),
    }
}

fn automation_of(form: &Submitted) -> Automation {
    Automation {
        scan_interval_minutes: form.filled("interval").and_then(|m| m.parse().ok()),
        auto_trickplay: form.ticked("trickplay"),
    }
}

#[component]
fn AddLibrary(adding: RwSignal<bool>, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let changed = use_changes().libraries;
    let library_type = RwSignal::new(LibraryType::Shows);
    let with_naming = RwSignal::new(false);
    let naming = move || {
        with_naming.get().then(|| {
            view! {
                <NamingFields
                    prefix="add".to_string()
                    library_type=library_type.get()
                    naming=Naming::default()
                />
            }
        })
    };
    let submit = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let scan_now = form.ticked("scan");
        let new = NewLibrary {
            name: form.text("name"),
            library_type: library_type.get_untracked(),
            roots: form
                .text("roots")
                .split(',')
                .map(str::trim)
                .filter(|root| !root.is_empty())
                .map(String::from)
                .collect(),
            naming: with_naming.get_untracked().then(|| naming_of(&form)),
            automation: automation_of(&form),
        };
        let request = async move {
            let library = admin::create_library(&new).await?;
            changed.notify();
            // It's there now, whatever comes of the scan.
            adding.try_set(false);
            if scan_now {
                admin::start_scan(library.id).await?;
            }
            Ok(())
        };
        actor.tell("Library added.", request);
    };
    // Which naming fields there are follows from these.
    let change = move |event: ev::Event| {
        let input = event_target::<web_sys::HtmlInputElement>(&event);
        match input.name().as_str() {
            "type" => library_type.set(match input.value().as_str() {
                "movies" => LibraryType::Movies,
                _ => LibraryType::Shows,
            }),
            "naming" => with_naming.set(input.checked()),
            _ => {}
        }
    };
    view! {
        <Card id="add-library-card">
            <h3 class="mb-4 font-semibold">"New library"</h3>
            <form id="add-library-form" on:change=change on:submit=submit>
                <div class="grid gap-x-4 sm:grid-cols-2">
                    <Field id="library_name" name="name" label="Name" placeholder="TV" required=true />
                    <Select id="library_type" name="type" label="Type" choices=TYPES selected="shows" />
                </div>
                <Field
                    id="library_roots"
                    name="roots"
                    label="Folders"
                    placeholder="/mnt/media/TV, /mnt/disk2/TV"
                    required=true
                />
                <Select
                    id="library_interval"
                    name="interval"
                    label="Scan"
                    choices=SCAN_INTERVALS
                    selected=""
                />
                <Checkbox
                    id="library_trickplay"
                    name="trickplay"
                    label="Trickplay for new titles"
                    checked=false
                />
                <Checkbox id="library_scan" name="scan" label="Scan it straight away" checked=true />
                <Checkbox
                    id="library_naming"
                    name="naming"
                    label="Custom naming templates"
                    checked=false
                />
                {naming}
                <div class="flex gap-2">
                    <button class=primary() disabled=actor.busy>
                        "Add library"
                    </button>
                    <button type="button" class=ghost(Size::Md) on:click=move |_| adding.set(false)>
                        "Cancel"
                    </button>
                </div>
            </form>
        </Card>
    }
}

// ---- one library ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Folders,
    Automation,
    Naming,
    History,
}

const PANELS: [(Panel, &str); 4] = [
    (Panel::Folders, "Folders"),
    (Panel::Automation, "Automation"),
    (Panel::Naming, "Naming"),
    (Panel::History, "Scan history"),
];

/// "every 6 hours", "every 90 minutes", "every day".
fn interval_label(minutes: i64) -> String {
    let (size, unit) = match minutes {
        m if m % 10_080 == 0 => (10_080, "week"),
        m if m % 1440 == 0 => (1440, "day"),
        m if m % 60 == 0 => (60, "hour"),
        _ => (1, "minute"),
    };
    match minutes / size {
        1 => format!("every {unit}"),
        count => format!("every {count} {unit}s"),
    }
}

/// "Movies · 412 titles · scans every hour · trickplay"
fn summary(entry: &Entry) -> String {
    let library = &entry.library;
    let kind = match library.library_type {
        LibraryType::Shows => "TV shows",
        LibraryType::Movies => "Movies",
    };
    let scans = library
        .scan_interval_minutes
        .map(|minutes| format!("scans {}", interval_label(minutes)));
    let trickplay = library.auto_trickplay.then(|| "trickplay".to_string());
    join(
        [
            Some(kind.to_string()),
            Some(pluralize(entry.titles as i64, "title")),
            scans,
            trickplay,
        ]
        .into_iter()
        .flatten(),
    )
}

#[component]
fn StatusPill(scan: Scan) -> impl IntoView {
    let (colour, text) = match scan.status {
        ScanStatus::Queued => ("bg-accent/20 text-accent", "queued"),
        ScanStatus::Running => ("bg-accent/20 text-accent", "running"),
        ScanStatus::Completed => ("bg-emerald-500/15 text-emerald-300", "completed"),
        ScanStatus::Failed => ("bg-danger/15 text-danger", "failed"),
        ScanStatus::Cancelled => ("bg-danger/15 text-danger", "cancelled"),
    };
    view! {
        <span
            title=scan.error
            class=format!("inline-block px-2 py-0.5 text-xs font-semibold {colour}")
        >
            {text}
        </span>
    }
}

fn last_scan(library_id: i64, latest: Option<Scan>) -> AnyView {
    let Some(scan) = latest else {
        return view! { <p class="text-sm text-muted">"Never scanned."</p> }.into_any();
    };
    let at = scan
        .finished_at
        .as_ref()
        .or(scan.started_at.as_ref())
        .unwrap_or(&scan.queued_at);
    let counts = format!(
        "{} · {} found, {} added, {} updated, {} removed",
        since(at),
        scan.files_found,
        scan.files_added,
        scan.files_updated,
        scan.files_removed
    );
    let failed = (scan.files_failed > 0).then(|| {
        view! { <span class="text-danger">{format!(", {} failed", scan.files_failed)}</span> }
    });
    let keyframes = (scan.keyframes_total > 0).then(|| {
        let text = format!(
            " · keyframes read {}/{}",
            scan.keyframes_done, scan.keyframes_total
        );
        view! { <span id=format!("keyframes-{library_id}")>{text}</span> }
    });
    view! {
        <div class="flex flex-wrap items-center gap-3 text-sm">
            <StatusPill scan=scan.clone() />
            <span class="text-muted">{counts} {failed} {keyframes}</span>
        </div>
    }
    .into_any()
}

/// The name, which a double click turns into a field.
#[component]
fn Name(id: i64, name: Memo<String>, actor: Actor) -> impl IntoView {
    let changed = use_changes().libraries;
    let renaming = RwSignal::new(false);
    let input = NodeRef::<Input>::new();
    input.on_load(|input| {
        input.focus().expect("a field in the page takes the focus");
        input.select();
    });
    let submit = move |event: ev::SubmitEvent| {
        let new = Submitted::of(&event).text("name");
        let request = async move { admin::rename_library(id, &new).await };
        actor.run(request, move |()| {
            changed.notify();
            renaming.try_set(false);
            actor.flash.info("Renamed.");
        });
    };
    move || {
        if renaming.get() {
            view! {
                <form id=format!("rename-{id}") on:submit=submit>
                    <input
                        node_ref=input
                        type="text"
                        name="name"
                        id=format!("name-{id}")
                        value=name.get_untracked()
                        aria-label="Library name"
                        required
                        class="w-full border border-accent bg-bg px-2 py-0.5 text-lg font-semibold outline-none"
                        on:blur=move |_| {
                            renaming.try_set(false);
                        }
                        on:keydown=move |event| {
                            if event.key() == "Escape" {
                                renaming.set(false);
                            }
                        }
                    />
                </form>
            }
            .into_any()
        } else {
            view! {
                <h3
                    id=format!("library-name-{id}")
                    title="Double-click to rename"
                    class="cursor-text text-lg font-semibold"
                    on:dblclick=move |_| renaming.set(true)
                >
                    {name}
                </h3>
            }
            .into_any()
        }
    }
}

#[component]
fn LibraryCard(id: i64, entry: Memo<Entry>, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let changed = use_changes().libraries;
    let library = Memo::new(move |_| entry.with(|e| e.library.clone()));
    let name = Memo::new(move |_| library.with(|l| l.name.clone()));
    let scans = Memo::new(move |_| entry.with(|e| e.scans.clone()));
    let refreshing = Memo::new(move |_| entry.with(|e| e.refreshing));
    let scanning = Memo::new(move |_| {
        scans.with(|scans| {
            scans
                .first()
                .is_some_and(|s| matches!(s.status, ScanStatus::Queued | ScanStatus::Running))
        })
    });
    let open = RwSignal::new(None::<Panel>);

    let roots = move || {
        library.with(|library| {
            library
                .roots
                .iter()
                .map(|root| {
                    let path = display_path(&root.path);
                    view! { <p class="mt-1 font-mono text-xs text-muted">{path}</p> }
                })
                .collect_view()
        })
    };
    let tabs = PANELS
        .map(|(panel, label)| {
            let expanded = Memo::new(move |_| open.get() == Some(panel));
            view! {
                <button
                    type="button"
                    aria-expanded=move || expanded.get().to_string()
                    class=move || text_button(expanded.get())
                    on:click=move |_| open.set((!expanded.get_untracked()).then_some(panel))
                >
                    {label}
                </button>
            }
        })
        .collect_view();
    let panel = move || {
        open.get().map(|panel| {
            let content = match panel {
                Panel::Folders => {
                    (move || view! { <Folders library=library.get() actor /> }).into_any()
                }
                Panel::Automation => {
                    (move || view! { <AutomationForm library=library.get() actor /> }).into_any()
                }
                Panel::Naming => {
                    (move || view! { <NamingForm library=library.get() actor /> }).into_any()
                }
                Panel::History => (move || history(id, scans.get())).into_any(),
            };
            view! { <div class=PANEL_CLASS>{content}</div> }
        })
    };
    let queue_trickplay = move |_| {
        actor.run(admin::queue_trickplay(id), move |queued| {
            actor.flash.info(match queued {
                0 => "Everything has thumbnails or is queued.".to_string(),
                n => format!("Queued {}.", pluralize(n, "file")),
            });
        });
    };
    let delete = move |_| {
        let question = format!(
            "Delete {}? Its titles, scans, metadata, and everyone's progress on them go. The files on disk are left alone.",
            name.get_untracked()
        );
        if confirm(&question) {
            actor.run(admin::delete_library(id), move |()| {
                changed.notify();
                actor.flash.info("Library deleted.");
            });
        }
    };
    view! {
        <Card id=format!("library-{id}")>
            <header class="flex flex-wrap items-start justify-between gap-4">
                <div>
                    <Name id name actor />
                    <p class="text-sm text-muted">{move || entry.with(summary)}</p>
                    {roots}
                </div>
                <div class="flex flex-wrap gap-2">
                    <button
                        id=format!("refresh-metadata-{id}")
                        class=ghost(Size::Md)
                        disabled=refreshing
                        on:click=move |_| actor.run(admin::refresh_library(id), |()| {})
                    >
                        {move || if refreshing.get() { "Refreshing…" } else { "Refresh metadata" }}
                    </button>
                    <button
                        id=format!("scan-{id}")
                        class=ghost(Size::Md)
                        disabled=scanning
                        on:click=move |_| actor.run(admin::start_scan(id), |()| {})
                    >
                        {move || if scanning.get() { "Scanning…" } else { "Scan now" }}
                    </button>
                    <button id=format!("delete-library-{id}") class=danger(Size::Md) on:click=delete>
                        "Delete"
                    </button>
                </div>
            </header>
            <div class="mt-4">{move || last_scan(id, scans.with(|s| s.first().cloned()))}</div>
            <div class="mt-4 flex flex-wrap gap-4 text-sm">
                {tabs}
                <button type="button" class=text_button(false) on:click=queue_trickplay>
                    "Queue trickplay"
                </button>
            </div>
            {panel}
        </Card>
    }
}

#[component]
fn Folders(library: ManagedLibrary, actor: Actor) -> impl IntoView {
    let id = library.id;
    let only = library.roots.len() <= 1;
    let roots = library
        .roots
        .into_iter()
        .map(|root| {
            let remove = move |_| {
                if confirm("Remove this folder? Its files leave the library.") {
                    actor.tell("Folder removed.", admin::remove_root(id, root.id));
                }
            };
            view! {
                <li class="flex items-center justify-between gap-3 px-3 py-2">
                    <code class="text-sm">{display_path(&root.path)}</code>
                    <button class=ghost(Size::Sm) disabled=only on:click=remove>
                        "Remove"
                    </button>
                </li>
            }
        })
        .collect_view();
    let add = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let path = form.text("path").trim().to_string();
        actor.run(async move { admin::add_root(id, &path).await }, move |()| {
            form.reset();
            actor.flash.info("Folder added.");
        });
    };
    view! {
        <ul class=format!("mb-4 {LIST_CLASS}")>{roots}</ul>
        <form id=format!("add-root-{id}") class="flex items-start gap-2" on:submit=add>
            <input
                id=format!("root-path-{id}")
                name="path"
                aria-label="Folder"
                placeholder="/mnt/disk2/TV"
                autocomplete="off"
                required
                class=FIELD_CLASS
            />
            <button class=format!("shrink-0 {}", ghost(Size::Md)) disabled=actor.busy>
                "Add folder"
            </button>
        </form>
    }
}

#[component]
fn AutomationForm(library: ManagedLibrary, actor: Actor) -> impl IntoView {
    let id = library.id;
    let interval = library.scan_interval_minutes.map(|m| m.to_string());
    // One set some other way that isn't among the choices is offered too.
    let other = interval
        .clone()
        .filter(|m| !SCAN_INTERVALS.iter().any(|(_, value)| value == m));
    let options = SCAN_INTERVALS
        .iter()
        .map(|(label, value)| (label.to_string(), value.to_string()))
        .chain(other.map(|m| (format!("Every {m} minutes"), m)))
        .map(|(label, value)| {
            let selected = value == interval.clone().unwrap_or_default();
            view! {
                <option value=value selected=selected>
                    {label}
                </option>
            }
        })
        .collect_view();
    let save = move |event: ev::SubmitEvent| {
        let automation = automation_of(&Submitted::of(&event));
        actor.tell("Saved.", async move {
            admin::save_automation(id, &automation).await
        });
    };
    view! {
        <form id=format!("automation-{id}") on:submit=save>
            <select
                id=format!("interval-{id}")
                name="interval"
                aria-label="Scan"
                class=format!("mb-3 {FIELD_CLASS}")
            >
                {options}
            </select>
            <Checkbox
                id=format!("trickplay-{id}")
                name="trickplay"
                label="Trickplay for new titles"
                checked=library.auto_trickplay
            />
            <button class=primary() disabled=actor.busy>
                "Save"
            </button>
        </form>
    }
}

#[component]
fn NamingForm(library: ManagedLibrary, actor: Actor) -> impl IntoView {
    let id = library.id;
    let save = move |event: ev::SubmitEvent| {
        let naming = naming_of(&Submitted::of(&event));
        actor.tell("Templates saved.", async move {
            admin::save_naming(id, &naming).await
        });
    };
    view! {
        <form id=format!("naming-{id}") on:submit=save>
            <NamingFields
                prefix=format!("naming-{id}")
                library_type=library.library_type
                naming=library.naming.unwrap_or_default()
            />
            <button class=primary() disabled=actor.busy>
                "Save templates"
            </button>
        </form>
    }
}

fn history(library_id: i64, scans: Vec<Scan>) -> AnyView {
    if scans.is_empty() {
        return view! { <p class="text-sm text-muted">"No scans yet."</p> }.into_any();
    }
    let rows = scans
        .into_iter()
        .map(|scan| {
            view! {
                <tr>
                    <td>{since(&scan.queued_at)}</td>
                    <td>
                        <StatusPill scan=scan.clone() />
                    </td>
                    <td>{scan.files_found}</td>
                    <td>{scan.files_added}</td>
                    <td>{scan.files_updated}</td>
                    <td>{scan.files_removed}</td>
                    <td>{scan.files_failed}</td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <Table
            id=format!("scans-{library_id}")
            headers=&["Queued", "Status", "Found", "Added", "Updated", "Removed", "Failed"]
        >
            {rows}
        </Table>
    }
    .into_any()
}

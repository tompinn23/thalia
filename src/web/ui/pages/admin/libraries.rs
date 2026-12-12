//! Libraries: scan them, refresh their metadata, see how scans went, manage folders, timed
//! scans and naming templates, rename and delete them, and add new ones.
//!
//! The page reloads every few seconds, which is how scan and refresh progress arrive.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::{Deserialize, Serialize};

use super::{admin, danger, ghost, primary, table, text_button};
use crate::db::models::Scan;
use crate::libraries::{LibraryError, LibrarySettings, LibraryType, NewLibrary};
use crate::media::{Library, LibraryNaming};
use crate::metadata::RefreshError;
use crate::scanner::ScanError;
use crate::trickplay::TrickplayError;
use crate::web::api::library_manage::delete_library;
use crate::web::ui::components::{
    CardKind, Input, Size, card, checkbox, choice, empty, fragments, meta, section, select,
};
use crate::web::ui::helpers::{
    SCAN_INTERVALS, ago, display_path, interval_label, parse_id, pluralize,
};
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Panel {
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

/// The naming templates' fields, as a form sends them: blank for none.
#[derive(Clone, Default, Deserialize)]
pub struct NamingFields {
    #[serde(default)]
    show_folder: String,
    #[serde(default)]
    season_folder: String,
    #[serde(default)]
    episode: String,
    #[serde(default)]
    movie_folder: String,
    #[serde(default)]
    movie_file: String,
}

impl NamingFields {
    fn naming(&self) -> LibraryNaming {
        let filled = |value: &str| {
            let value = value.trim();
            (!value.is_empty()).then(|| value.to_string())
        };
        LibraryNaming {
            show_folder: filled(&self.show_folder),
            season_folder: filled(&self.season_folder),
            episode: filled(&self.episode),
            movie_folder: filled(&self.movie_folder),
            movie_file: filled(&self.movie_file),
        }
    }

    fn of(naming: &LibraryNaming) -> Self {
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        NamingFields {
            show_folder: text(&naming.show_folder),
            season_folder: text(&naming.season_folder),
            episode: text(&naming.episode),
            movie_folder: text(&naming.movie_folder),
            movie_file: text(&naming.movie_file),
        }
    }
}

/// The new-library form. Kept as typed, so the naming fields can follow the type.
#[derive(Clone, Deserialize)]
pub struct AddForm {
    #[serde(default)]
    name: String,
    #[serde(rename = "type")]
    library_type: LibraryType,
    /// Comma separated.
    #[serde(default)]
    roots: String,
    #[serde(default)]
    scan_interval_minutes: String,
    #[serde(default)]
    auto_trickplay: bool,
    #[serde(default)]
    scan_now: bool,
    #[serde(default)]
    with_naming: bool,
    #[serde(flatten)]
    naming: NamingFields,
}

#[derive(Deserialize)]
pub struct RenameForm {
    library_id: i64,
    name: String,
}

#[derive(Deserialize)]
pub struct RootForm {
    library_id: i64,
    path: String,
}

#[derive(Deserialize)]
pub struct AutomationForm {
    library_id: i64,
    #[serde(default)]
    scan_interval_minutes: String,
    #[serde(default)]
    auto_trickplay: bool,
}

#[derive(Deserialize)]
pub struct NamingForm {
    library_id: i64,
    #[serde(flatten)]
    naming: NamingFields,
}

#[derive(Event)]
pub enum LibrariesEvent {
    ShowAdd,
    HideAdd,
    #[event(form)]
    ChangeAdd(AddForm),
    #[event(form)]
    Create(AddForm),
    TogglePanel {
        id: i64,
        panel: Panel,
    },
    Scan {
        id: i64,
    },
    RefreshMetadata {
        id: i64,
    },
    QueueTrickplay {
        id: i64,
    },
    #[event(form)]
    AddRoot(RootForm),
    RemoveRoot {
        id: i64,
        root: i64,
    },
    #[event(form)]
    SaveAutomation(AutomationForm),
    StartRename {
        id: i64,
    },
    CancelRename,
    #[event(form)]
    Rename(RenameForm),
    Delete {
        id: i64,
    },
    #[event(form)]
    SaveNaming(NamingForm),
}

struct Entry {
    library: Library,
    /// Newest first.
    scans: Vec<Scan>,
    titles: i64,
}

pub struct Libraries {
    entries: Vec<Entry>,
    add: Option<AddForm>,
    /// The open panel of each library.
    panels: HashMap<i64, Panel>,
    renaming: Option<i64>,
    refreshing: HashSet<i64>,
}

async fn entries(cx: &Cx<'_>) -> ViewResult<Vec<Entry>> {
    let mut entries = Vec::new();
    for library in cx.app.media.list_libraries().await? {
        let scans = cx.app.scanner.list_scans(library.id).await?;
        let titles = cx.app.libraries.count_titles(library.id).await?;
        entries.push(Entry {
            library,
            scans,
            titles,
        });
    }
    Ok(entries)
}

/// Reports a change to a library; true when it was made.
fn report<T>(cx: &mut Cx<'_>, result: Result<T, LibraryError>, message: &str) -> ViewResult<bool> {
    match result {
        Ok(_) => {
            cx.flash.info(message);
            Ok(true)
        }
        Err(error @ (LibraryError::Db(_) | LibraryError::Other(_))) => Err(error.into()),
        Err(error) => {
            cx.flash.error(error);
            Ok(false)
        }
    }
}

fn interval_select(id: &str, selected: &str) -> Rendered {
    let choices: Vec<_> = SCAN_INTERVALS
        .iter()
        .map(|(label, value)| choice(*label, *value))
        .collect();
    select(
        id,
        "scan_interval_minutes",
        Some("Scan"),
        &choices,
        selected,
        None,
    )
}

fn naming_inputs(prefix: &str, library_type: &str, values: &NamingFields) -> Rendered {
    let shows = [
        (
            "show_folder",
            "Show folder",
            "{Series TitleYear} {imdb-{ImdbId}}",
            &values.show_folder,
        ),
        (
            "season_folder",
            "Season folder",
            "Season {season:00}",
            &values.season_folder,
        ),
        (
            "episode",
            "Episode file",
            "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle}",
            &values.episode,
        ),
    ];
    let movies = [
        (
            "movie_folder",
            "Movie folder",
            "{Movie CleanTitle} ({Release Year})",
            &values.movie_folder,
        ),
        (
            "movie_file",
            "Movie file",
            "{Movie CleanTitle} ({Release Year}) [{Quality Full}]",
            &values.movie_file,
        ),
    ];
    let fields = if library_type == "shows" {
        shows.to_vec()
    } else {
        movies.to_vec()
    };
    let inputs = fields
        .into_iter()
        .map(|(name, label, placeholder, value)| {
            Input {
                id: &format!("{prefix}-{name}"),
                name,
                label: Some(label),
                placeholder: Some(placeholder),
                value,
                ..Default::default()
            }
            .render()
        })
        .collect();
    html! { <div class="font-mono text-sm">{fragments(inputs)}</div> }
}

fn add_card(form: &AddForm) -> Rendered {
    let types = [choice("TV shows", "shows"), choice("Movies", "movies")];
    let naming = form
        .with_naming
        .then(|| naming_inputs("add", form.library_type.as_str(), &form.naming));
    let content = html! {
        <h3 class="mb-4 font-semibold">"New library"</h3>
        <form id="add-library-form" phx-change={LibrariesEvent::CHANGE_ADD} phx-submit={LibrariesEvent::CREATE}>
            <div class="grid gap-x-4 sm:grid-cols-2">
                {Input {
                    id: "library_name",
                    name: "name",
                    label: Some("Name"),
                    value: &form.name,
                    placeholder: Some("TV"),
                    required: true,
                    ..Default::default()
                }
                .render()}
                {select("library_type", "type", Some("Type"), &types, form.library_type.as_str(), None)}
            </div>
            {Input {
                id: "library_roots",
                name: "roots",
                label: Some("Folders"),
                value: &form.roots,
                placeholder: Some("/mnt/media/TV, /mnt/disk2/TV"),
                required: true,
                ..Default::default()
            }
            .render()}
            <p class="-mt-2 mb-4 text-xs text-muted">"Comma separated paths on the server."</p>
            {interval_select("library_scan_interval_minutes", &form.scan_interval_minutes)}
            {checkbox("library_auto_trickplay", "auto_trickplay", "Trickplay for new titles", form.auto_trickplay, false)}
            {checkbox("library_scan_now", "scan_now", "Scan it straight away", form.scan_now, false)}
            {checkbox("library_with_naming", "with_naming", "Custom naming templates", form.with_naming, false)}
            {naming}
            <div class="flex gap-2">
                <button class={primary()} phx-disable-with="Adding…">"Add library"</button>
                <button type="button" class={ghost(Size::Md)} phx-click={LibrariesEvent::HideAdd}>"Cancel"</button>
            </div>
        </form>
    };
    card(Some("add-library-card"), CardKind::Normal, content)
}

fn status_pill(status: &str, error: Option<&str>) -> Rendered {
    let colour = match status {
        "queued" | "running" => "bg-accent/20 text-accent",
        "completed" => "bg-emerald-500/15 text-emerald-300",
        _ => "bg-danger/15 text-danger",
    };
    html! {
        <span title={error} class={format!("inline-block px-2 py-0.5 text-xs font-semibold {colour}")}>
            {status}
        </span>
    }
}

fn last_scan(library_id: i64, latest: Option<&Scan>) -> Rendered {
    let Some(scan) = latest else {
        return meta("Never scanned.");
    };
    let at = scan
        .finished_at
        .or(scan.started_at)
        .unwrap_or(scan.queued_at);
    let counts = format!(
        "{} · {} found, {} added, {} updated, {} removed",
        ago(at.0),
        scan.files_found,
        scan.files_added,
        scan.files_updated,
        scan.files_removed
    );
    let failed = (scan.files_failed > 0).then(|| {
        html! { <span class="text-danger">{format!(", {} failed", scan.files_failed)}</span> }
    });
    let keyframes = (scan.keyframes_total > 0).then(|| {
        let text = format!(
            " · keyframes read {}/{}",
            scan.keyframes_done, scan.keyframes_total
        );
        html! { <span id={format!("keyframes-{library_id}")}>{text}</span> }
    });
    html! {
        <div class="flex flex-wrap items-center gap-3 text-sm">
            {status_pill(&scan.status, scan.error.as_deref())}
            <span class="text-muted">{counts} {failed} {keyframes}</span>
        </div>
    }
}

fn folders(library: &Library) -> Rendered {
    let only = library.roots.len() <= 1;
    let roots = keyed(
        &library.roots,
        |root| root.id,
        |root| {
            html! {
                <li class="flex items-center justify-between gap-3 px-3 py-2">
                    <code class="text-sm">{display_path(&root.path)}</code>
                    <button
                        class={ghost(Size::Sm)}
                        phx-click={LibrariesEvent::RemoveRoot { id: library.id, root: root.id }}
                        disabled={only}
                        title={only.then_some("A library keeps at least one folder")}
                        data-confirm="Remove this folder? Its files leave the library."
                    >
                        "Remove"
                    </button>
                </li>
            }
        },
    );
    html! {
        <ul class="mb-4 divide-y divide-line border border-line">{roots}</ul>
        <form id={format!("add-root-{}", library.id)} phx-submit={LibrariesEvent::ADD_ROOT} class="flex items-start gap-2">
            <input type="hidden" name="library_id" value={library.id}>
            {Input {
                id: &format!("root-path-{}", library.id),
                name: "path",
                aria_label: Some("Folder"),
                placeholder: Some("/mnt/disk2/TV"),
                required: true,
                ..Default::default()
            }
            .render()}
            <button class={ghost(Size::Md)}>"Add folder"</button>
        </form>
    }
}

fn automation(library: &Library) -> Rendered {
    let interval = library
        .scan_interval_minutes
        .map(|m| m.to_string())
        .unwrap_or_default();
    html! {
        <form id={format!("automation-{}", library.id)} phx-submit={LibrariesEvent::SAVE_AUTOMATION}>
            <input type="hidden" name="library_id" value={library.id}>
            {interval_select(&format!("interval-{}", library.id), &interval)}
            {checkbox(&format!("trickplay-{}", library.id), "auto_trickplay", "Trickplay for new titles", library.auto_trickplay, false)}
            <button class={primary()} phx-disable-with="Saving…">"Save"</button>
        </form>
    }
}

fn naming(library: &Library) -> Rendered {
    let values = library
        .naming
        .as_ref()
        .map(NamingFields::of)
        .unwrap_or_default();
    html! {
        <p class="mb-4 text-sm text-muted">
            "Sonarr/Radarr token syntax, tried before the built-in patterns. Leave a field blank to use only the built-in ones. Takes effect on the next scan."
        </p>
        <form id={format!("naming-{}", library.id)} phx-submit={LibrariesEvent::SAVE_NAMING}>
            <input type="hidden" name="library_id" value={library.id}>
            {naming_inputs(&format!("naming-{}", library.id), &library.library_type, &values)}
            <button class={primary()} phx-disable-with="Saving…">"Save templates"</button>
        </form>
    }
}

fn history(library_id: i64, scans: &[Scan]) -> Rendered {
    if scans.is_empty() {
        return meta("No scans yet.");
    }
    let rows = scans
        .iter()
        .map(|scan| {
            html! {
                <tr>
                    <td>{ago(scan.queued_at.0)}</td>
                    <td>{status_pill(&scan.status, scan.error.as_deref())}</td>
                    <td>{scan.files_found}</td>
                    <td>{scan.files_added}</td>
                    <td>{scan.files_updated}</td>
                    <td>{scan.files_removed}</td>
                    <td>{scan.files_failed}</td>
                </tr>
            }
        })
        .collect();
    table(
        &format!("scans-{library_id}"),
        &[
            "Queued", "Status", "Found", "Added", "Updated", "Removed", "Failed",
        ],
        rows,
    )
}

/// "Movies · 412 titles · scans every hour · trickplay"
fn summary(entry: &Entry) -> String {
    let library = &entry.library;
    let kind = if library.library_type == "shows" {
        "TV shows"
    } else {
        "Movies"
    };
    [
        Some(kind.to_string()),
        Some(pluralize(entry.titles, "title")),
        library
            .scan_interval_minutes
            .map(|m| format!("scans {}", interval_label(m))),
        library.auto_trickplay.then(|| "trickplay".to_string()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

impl Libraries {
    fn library_card(&self, entry: &Entry) -> Rendered {
        let library = &entry.library;
        let id = library.id;
        let latest = entry.scans.first();
        let scanning = latest.is_some_and(|s| matches!(s.status.as_str(), "queued" | "running"));
        let refreshing = self.refreshing.contains(&id);
        let open = self.panels.get(&id).copied();

        let name = if self.renaming == Some(id) {
            html! {
                <form id={format!("rename-{id}")} phx-submit={LibrariesEvent::RENAME}>
                    <input type="hidden" name="library_id" value={id}>
                    <input
                        type="text"
                        name="name"
                        id={format!("name-{id}")}
                        value={library.name.as_str()}
                        aria-label="Library name"
                        required
                        phx-hook="SelectOnMount"
                        phx-keydown={LibrariesEvent::CancelRename}
                        phx-key="Escape"
                        phx-blur={LibrariesEvent::CancelRename}
                        class="w-full border border-accent bg-bg px-2 py-0.5 text-lg font-semibold outline-none"
                    >
                </form>
            }
        } else {
            html! {
                <h3
                    id={format!("library-name-{id}")}
                    phx-hook="RenameOnDoubleClick"
                    data-library-id={id}
                    title="Double-click to rename"
                    class="cursor-text text-lg font-semibold"
                >
                    {library.name.as_str()}
                </h3>
            }
        };
        let roots = fragments(
            library
                .roots
                .iter()
                .map(|root| {
                    html! { <p class="mt-1 font-mono text-xs text-muted">{display_path(&root.path)}</p> }
                })
                .collect(),
        );
        let tabs = fragments(
            PANELS
                .iter()
                .map(|(panel, label)| {
                    let expanded = open == Some(*panel);
                    html! {
                        <button
                            type="button"
                            phx-click={LibrariesEvent::TogglePanel { id, panel: *panel }}
                            aria-expanded={expanded.to_string()}
                            class={text_button(expanded)}
                        >
                            {*label}
                        </button>
                    }
                })
                .collect(),
        );
        let panel = open.map(|panel| {
            let content = match panel {
                Panel::Folders => folders(library),
                Panel::Automation => automation(library),
                Panel::Naming => naming(library),
                Panel::History => history(id, &entry.scans),
            };
            html! { <div class="mt-4 border-t border-line pt-4">{content}</div> }
        });
        let confirm = format!(
            "Delete {}? Its titles, scans, metadata, and everyone's progress on them go. The files on disk are left alone.",
            library.name
        );

        let content = html! {
            <header class="flex flex-wrap items-start justify-between gap-4">
                <div>
                    {name}
                    {meta(summary(entry))}
                    {roots}
                </div>
                <div class="flex flex-wrap gap-2">
                    <button
                        id={format!("refresh-metadata-{id}")}
                        class={ghost(Size::Md)}
                        phx-click={LibrariesEvent::RefreshMetadata { id }}
                        disabled={refreshing}
                    >
                        {if refreshing { "Refreshing…" } else { "Refresh metadata" }}
                    </button>
                    <button
                        id={format!("scan-{id}")}
                        class={ghost(Size::Md)}
                        phx-click={LibrariesEvent::Scan { id }}
                        disabled={scanning}
                    >
                        {if scanning { "Scanning…" } else { "Scan now" }}
                    </button>
                    <button
                        id={format!("delete-library-{id}")}
                        class={danger(Size::Md)}
                        phx-click={LibrariesEvent::Delete { id }}
                        data-confirm={confirm}
                    >
                        "Delete"
                    </button>
                </div>
            </header>
            <div class="mt-4">{last_scan(id, latest)}</div>
            <div class="mt-4 flex flex-wrap gap-4 text-sm">
                {tabs}
                <button type="button" phx-click={LibrariesEvent::QueueTrickplay { id }} class={text_button(false)}>
                    "Queue trickplay"
                </button>
            </div>
            {panel}
        };
        card(Some(&format!("library-{id}")), CardKind::Normal, content)
    }

    async fn create(&mut self, cx: &mut Cx<'_>, form: AddForm) -> ViewResult<()> {
        let roots = form
            .roots
            .split(',')
            .map(str::trim)
            .filter(|root| !root.is_empty())
            .map(String::from)
            .collect();
        let attrs = NewLibrary {
            name: form.name.clone(),
            library_type: form.library_type,
            roots,
            naming: form.with_naming.then(|| form.naming.naming()),
            scan_interval_minutes: parse_id(&form.scan_interval_minutes),
            auto_trickplay: form.auto_trickplay,
        };
        match cx.app.libraries.create_library(attrs).await {
            Ok(library) => {
                if form.scan_now {
                    cx.app.scanner.start_scan(library.id).await?;
                }
                cx.flash.info("Library added.");
                self.add = None;
            }
            Err(error @ (LibraryError::Db(_) | LibraryError::Other(_))) => return Err(error.into()),
            Err(error) => {
                cx.flash.error(error);
                self.add = Some(form);
            }
        }
        Ok(())
    }

    /// Says how the refreshes that stopped since the last look went.
    fn report_refreshes(&mut self, cx: &mut Cx<'_>) {
        let status = cx.app.metadata.refresh_status();
        let running: HashSet<i64> = status.running.iter().map(|r| r.library_id).collect();
        for id in self.refreshing.difference(&running) {
            let name = self
                .entries
                .iter()
                .find(|e| e.library.id == *id)
                .map_or_else(|| format!("library {id}"), |e| e.library.name.clone());
            match status.failed.iter().find(|f| f.library_id == *id) {
                Some(failure) => cx
                    .flash
                    .error(format!("Refreshing {name} failed: {}", failure.message)),
                None => cx.flash.info(format!("Metadata of {name} refreshed.")),
            }
        }
        self.refreshing = running;
    }
}

impl Page for Libraries {
    type Params = ();
    type Event = LibrariesEvent;
    const ACCESS: Access = Access::Admin;
    const REFRESH: Option<Duration> = Some(Duration::from_secs(2));

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Libraries {
            entries: entries(cx).await?,
            add: None,
            panels: HashMap::new(),
            renaming: None,
            refreshing: cx.app.metadata.refreshing_libraries().into_iter().collect(),
        }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: LibrariesEvent) -> ViewResult<(Self, Go)> {
        match event {
            LibrariesEvent::ShowAdd => {
                self.add = Some(AddForm {
                    name: String::new(),
                    library_type: LibraryType::Shows,
                    roots: String::new(),
                    scan_interval_minutes: String::new(),
                    auto_trickplay: false,
                    scan_now: true,
                    with_naming: false,
                    naming: NamingFields::default(),
                });
            }
            LibrariesEvent::HideAdd => self.add = None,
            LibrariesEvent::ChangeAdd(form) => self.add = Some(form),
            LibrariesEvent::Create(form) => self.create(cx, form).await?,
            LibrariesEvent::TogglePanel { id, panel } => {
                if self.panels.get(&id) == Some(&panel) {
                    self.panels.remove(&id);
                } else {
                    self.panels.insert(id, panel);
                }
            }
            LibrariesEvent::Scan { id } => match cx.app.scanner.start_scan(id).await {
                Ok(_) | Err(ScanError::AlreadyScanning { .. }) => {}
                Err(error @ ScanError::NotFound) => cx.flash.error(error),
                Err(error) => return Err(error.into()),
            },
            LibrariesEvent::RefreshMetadata { id } => {
                match cx.app.metadata.refresh_library(id).await {
                    Ok(()) => {
                        self.refreshing.insert(id);
                    }
                    Err(error @ RefreshError::Db(_)) => return Err(error.into()),
                    Err(error) => cx.flash.error(error),
                }
            }
            LibrariesEvent::QueueTrickplay { id } => {
                match cx.app.trickplay.queue_trickplay(id).await {
                    Ok(0) => cx.flash.info("Everything has thumbnails or is queued."),
                    Ok(n) => cx
                        .flash
                        .info(format!("Queued {n} files. See Tasks for progress.")),
                    Err(error @ (TrickplayError::NotFound | TrickplayError::Disabled)) => {
                        cx.flash.error(error)
                    }
                    Err(error) => return Err(error.into()),
                }
            }
            LibrariesEvent::AddRoot(form) => {
                let result = cx
                    .app
                    .libraries
                    .add_root(form.library_id, form.path.trim())
                    .await;
                if report(cx, result, "Folder added.")? {
                    // A scan already queued or running is fine: the folder is saved.
                    let _queued_or_running = cx.app.scanner.queue_scan(form.library_id).await?;
                }
            }
            LibrariesEvent::RemoveRoot { id, root } => {
                let result = cx.app.libraries.remove_root(id, root).await;
                if report(cx, result, "Folder removed.")? {
                    let _queued_or_running = cx.app.scanner.queue_scan(id).await?;
                }
            }
            LibrariesEvent::SaveAutomation(form) => {
                let settings = LibrarySettings {
                    scan_interval_minutes: parse_id(&form.scan_interval_minutes),
                    auto_trickplay: form.auto_trickplay,
                };
                let result = cx
                    .app
                    .libraries
                    .update_automation(form.library_id, settings)
                    .await;
                report(cx, result, "Saved.")?;
            }
            LibrariesEvent::StartRename { id } => self.renaming = Some(id),
            LibrariesEvent::CancelRename => self.renaming = None,
            LibrariesEvent::Rename(form) => {
                self.renaming = None;
                let result = cx
                    .app
                    .libraries
                    .rename_library(form.library_id, &form.name)
                    .await;
                report(cx, result, "Renamed.")?;
            }
            LibrariesEvent::Delete { id } => {
                let app = cx.app;
                let library = delete_library(
                    &app.media,
                    &app.libraries,
                    &app.scanner,
                    &app.metadata,
                    &app.segments,
                    id,
                )
                .await?;
                self.panels.remove(&id);
                self.refreshing.remove(&id);
                cx.flash.info(format!("Deleted {}.", library.name));
            }
            LibrariesEvent::SaveNaming(form) => {
                let result = cx
                    .app
                    .libraries
                    .update_naming(form.library_id, form.naming.naming())
                    .await;
                report(cx, result, "Templates saved.")?;
            }
        }
        self.entries = entries(cx).await?;
        Ok((self, Go::Stay))
    }

    async fn reload(mut self, cx: &mut Cx<'_>) -> ViewResult<Self> {
        self.entries = entries(cx).await?;
        self.report_refreshes(cx);
        Ok(self)
    }

    fn title(&self) -> String {
        "Libraries".into()
    }

    fn path(&self) -> String {
        "/admin".into()
    }

    fn render(&self, _viewer: &Viewer) -> Rendered {
        let actions = self.add.is_none().then(|| {
            html! {
                <button id="add-library" class={primary()} phx-click={LibrariesEvent::ShowAdd}>
                    "Add library"
                </button>
            }
        });
        let add = self.add.as_ref().map(add_card);
        let none = self.entries.is_empty().then(|| {
            empty(
                "no-libraries",
                "No libraries yet. Add one, pointing at a folder of shows or movies.",
            )
        });
        let cards = keyed(
            &self.entries,
            |entry| entry.library.id,
            |entry| self.library_card(entry),
        );
        let content = html! { {add} {none} {cards} };
        admin(section("libraries", "Libraries", actions, content))
    }
}

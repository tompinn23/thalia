//! The root document, the app shell (sidebar and top bar) and the flash messages.

use lv::{Event, Js, Page, Rendered, html, raw};
use serde::Deserialize;

use super::components::{avatar, fragments, icon};
use super::session::{Viewer, WebSession};
use super::view::Flash;
use crate::media::Library;

#[derive(Deserialize)]
pub struct SearchForm {
    pub q: String,
}

#[derive(Event)]
pub enum ShellEvent {
    ClearFlash,
    #[event(form)]
    NavSearch(SearchForm),
}

/// The HTML document around a LiveView.
pub fn root(page: Page<'_, WebSession>) -> Rendered {
    let title = match page.title {
        Some(title) => format!("{title} · calliope"),
        None => "calliope".to_string(),
    };
    let info = page
        .session
        .info
        .as_deref()
        .map(|m| static_flash("info", m));
    let error = page
        .session
        .error
        .as_deref()
        .map(|m| static_flash("error", m));
    html! {
        {raw("<!DOCTYPE html>")}
        <html lang="en" data-sidebar="expanded">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <meta name="color-scheme" content="dark">
                <meta name="theme-color" content="#141216">
                <title data-suffix=" · calliope" data-default="calliope">{title}</title>
                <link rel="icon" href="/images/calliope.svg" type="image/svg+xml">
                <link rel="icon" href="/favicon.ico" sizes="any">
                <link phx-track-static rel="stylesheet" href="/assets/css/app.css">
                <script defer phx-track-static src="/assets/js/app.js"></script>
                {page.scripts}
            </head>
            <body>
                {page.content}
                {info}
                {error}
            </body>
        </html>
    }
}

fn flash_box(kind: &str, message: &str) -> Rendered {
    let (class, mark) = match kind {
        "info" => (
            "flex w-80 sm:w-96 gap-3 border bg-surface-2 p-4 text-sm shadow-xl shadow-black/40 border-accent/60",
            "hero-information-circle",
        ),
        _ => (
            "flex w-80 sm:w-96 gap-3 border bg-surface-2 p-4 text-sm shadow-xl shadow-black/40 border-danger/70 text-danger",
            "hero-exclamation-circle",
        ),
    };
    html! {
        <div class={class}>
            {icon(mark, "size-5 shrink-0")}
            <div><p>{message}</p></div>
            <div class="flex-1"></div>
            <button type="button" class="group self-start cursor-pointer" aria-label="close">
                {icon("hero-x-mark", "size-5 opacity-40 group-hover:opacity-70")}
            </button>
        </div>
    }
}

/// A flash of the page load, outside the LiveView: app.js removes it when clicked.
fn static_flash(kind: &str, message: &str) -> Rendered {
    html! {
        <div id={format!("page-flash-{kind}")} data-dismiss role="alert" class="fixed top-4 right-4 z-50">
            {flash_box(kind, message)}
        </div>
    }
}

fn live_flash(kind: &str, message: &str) -> Rendered {
    let id = format!("flash-{kind}");
    let dismiss = Js::push(ShellEvent::ClearFlash).hide(&format!("#{id}"));
    html! {
        <div id={id} phx-click={dismiss} role="alert" class="fixed top-4 right-4 z-50">
            {flash_box(kind, message)}
        </div>
    }
}

const ACCOUNT_LINKS: [(&str, &str, &str); 4] = [
    ("/account", "Profile", "hero-user"),
    ("/account/playback", "Playback", "hero-play-circle"),
    ("/users/settings", "Email & password", "hero-lock-closed"),
    ("/account/devices", "Devices", "hero-device-phone-mobile"),
];

const ADMIN_LINKS: [(&str, &str, &str); 10] = [
    ("/admin", "Libraries", "hero-building-library"),
    ("/admin/metadata", "Metadata", "hero-identification"),
    ("/admin/tasks", "Tasks", "hero-cpu-chip"),
    ("/admin/health", "Health", "hero-heart"),
    ("/admin/server", "Server", "hero-server"),
    ("/admin/playback", "Playback", "hero-play-circle"),
    ("/admin/users", "Users", "hero-users"),
    ("/admin/apps", "Apps", "hero-squares-2x2"),
    ("/admin/security", "Security", "hero-shield-check"),
    ("/admin/logs", "Logs", "hero-document-text"),
];

const BROWSE_LINKS: [(&str, &str, &str); 3] = [
    ("/", "Home", "hero-home"),
    ("/collections", "Collections", "hero-rectangle-stack"),
    ("/playlists", "Playlists", "hero-queue-list"),
];

fn settings_path(path: &str) -> bool {
    ["/account", "/admin", "/users/settings"]
        .iter()
        .any(|root| path == *root || path.starts_with(&format!("{root}/")))
}

/// "/" and the section roots only match themselves; other links match their subpages too.
fn active(path: &str, current: &str) -> bool {
    if matches!(path, "/" | "/account" | "/admin") {
        path == current
    } else {
        current == path || current.starts_with(&format!("{path}/"))
    }
}

fn nav_link(path: &str, label: &str, mark: &str, current: Option<&str>) -> Rendered {
    let active = current.is_some_and(|current| active(path, current));
    let class = if active {
        "group flex items-center gap-3 border-l-2 px-3 py-2 text-sm transition border-accent bg-surface-2 text-ink"
    } else {
        "group flex items-center gap-3 border-l-2 px-3 py-2 text-sm transition border-transparent text-muted hover:bg-surface-2/60 hover:text-ink"
    };
    html! {
        <a
            href={path}
            data-phx-link="redirect"
            data-phx-link-state="push"
            title={label}
            aria-current={active.then_some("page")}
            class={class}
        >
            {icon(mark, "size-5 shrink-0")}
            <span class="hidden truncate md:inline collapsed:md:hidden">{label}</span>
        </a>
    }
}

fn nav_heading(text: &str) -> Rendered {
    html! {
        <p class="mt-5 mb-1 hidden px-3 text-xs font-semibold uppercase tracking-wider text-muted/70 md:block collapsed:md:hidden">
            {text}
        </p>
    }
}

fn nav_links(viewer: &Viewer, libraries: &[Library], path: &str) -> Vec<Rendered> {
    let fixed = |&(to, label, mark): &(&str, &str, &str)| nav_link(to, label, mark, Some(path));
    if settings_path(path) {
        let mut links = vec![
            nav_link("/", "Back to calliope", "hero-arrow-left", None),
            nav_heading("Account"),
        ];
        links.extend(ACCOUNT_LINKS.iter().map(fixed));
        if viewer.user.is_admin() {
            links.push(nav_heading("Admin"));
            links.extend(ADMIN_LINKS.iter().map(fixed));
        }
        return links;
    }
    let mut links: Vec<Rendered> = BROWSE_LINKS.iter().map(fixed).collect();
    if !libraries.is_empty() {
        links.push(nav_heading("Libraries"));
        links.extend(libraries.iter().map(|library| {
            let mark = if library.library_type == "shows" {
                "hero-tv"
            } else {
                "hero-film"
            };
            nav_link(
                &format!("/libraries/{}", library.id),
                &library.name,
                mark,
                Some(path),
            )
        }));
    }
    links
}

/// The sidebar, the top bar with search, the page and its flash messages.
pub fn app(
    viewer: &Viewer,
    libraries: &[Library],
    path: &str,
    flash: &Flash,
    content: Rendered,
) -> Rendered {
    let username = viewer.user.username.as_str();
    let collapse = Js::new().toggle_attribute("html", "data-sidebar", "collapsed", "expanded");
    html! {
        <div>
            <div class="flex min-h-screen">
                <aside
                    id="sidebar"
                    class="sticky top-0 flex h-screen shrink-0 flex-col border-r border-line bg-surface w-16 transition-[width] duration-200 md:w-60 collapsed:md:w-16"
                    aria-label="Main"
                >
                    <button
                        type="button"
                        id="sidebar-toggle"
                        class="flex h-16 w-full cursor-pointer items-center gap-3 px-4 text-left"
                        title="Collapse or expand"
                        phx-click={collapse}
                    >
                        <img src="/images/calliope-mark.svg" alt="" width="30" height="30" class="shrink-0">
                        <span class="hidden font-display text-xl tracking-wide md:inline collapsed:md:hidden">
                            "calliope"
                        </span>
                    </button>

                    <nav class="flex-1 overflow-y-auto px-2 py-2" aria-label="Sections">
                        {fragments(nav_links(viewer, libraries, path))}
                    </nav>

                    <div class="border-t border-line px-2 py-2">
                        <a
                            href="/account"
                            data-phx-link="redirect"
                            data-phx-link-state="push"
                            class="flex items-center gap-3 px-2 py-2 text-sm text-muted transition hover:text-ink"
                            title={format!("{username}: account")}
                        >
                            {avatar(username, "size-8 text-sm")}
                            <span class="hidden truncate md:inline collapsed:md:hidden">{username}</span>
                        </a>
                        <a
                            href="/users/log-out"
                            data-method="delete"
                            data-to="/users/log-out"
                            data-csrf={viewer.csrf.as_str()}
                            id="sign-out"
                            class="flex items-center gap-3 px-2 py-2 text-sm text-muted transition hover:text-ink"
                            title="Sign out"
                        >
                            {icon("hero-arrow-right-start-on-rectangle", "size-5 shrink-0 mx-1.5")}
                            <span class="hidden md:inline collapsed:md:hidden">"Sign out"</span>
                        </a>
                    </div>
                </aside>

                <div class="flex min-w-0 flex-1 flex-col">
                    <header class="flex h-16 items-center justify-end gap-4 px-[clamp(16px,4vw,48px)]">
                        <form id="nav-search" phx-submit={ShellEvent::NAV_SEARCH} class="relative w-full max-w-xs" role="search">
                            {icon("hero-magnifying-glass", "pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted")}
                            <input
                                type="search"
                                name="q"
                                placeholder="Search"
                                aria-label="Search titles"
                                autocomplete="off"
                                class="w-full border border-transparent bg-surface-2/70 py-2 pr-3 pl-9 text-sm outline-none transition placeholder:text-muted focus:border-accent focus:bg-surface-2"
                            >
                        </form>
                    </header>
                    <main class="flex-1 pb-16">{content}</main>
                </div>
            </div>
            <div id="flash-group" aria-live="polite">
                {flash.info.as_deref().map(|m| live_flash("info", m))}
                {flash.error.as_deref().map(|m| live_flash("error", m))}
            </div>
        </div>
    }
}

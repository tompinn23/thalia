//! The sidebar and the top bar around every page.

use leptos::ev;
use leptos::html::Input;
use leptos::prelude::*;
use leptos_router::NavigateOptions;
use leptos_router::components::Outlet;
use leptos_router::hooks::{use_location, use_navigate};
use wasm_bindgen::JsCast;

use crate::api::{self, ApiResult, Library, LibraryType, Me, Role};
use crate::changes::use_changes;
use crate::components::{Avatar, Icon};
use crate::flash::{FlashMessage, use_flash};
use crate::format::library_path;
use crate::pages::search::search_route;

/// The signed-in account.
#[derive(Clone, Copy)]
struct Viewer(LocalResource<ApiResult<Me>>);

/// The account, once it's known.
pub fn use_me() -> Signal<Option<Me>> {
    let Viewer(me) = expect_context();
    Signal::derive(move || me.get().and_then(Result::ok))
}

const BROWSE_LINKS: [(&str, &str, &str); 3] = [
    ("/", "Home", "hero-home"),
    ("/collections", "Collections", "hero-rectangle-stack"),
    ("/playlists", "Playlists", "hero-queue-list"),
];

const ACCOUNT_LINKS: [(&str, &str, &str); 5] = [
    ("/account", "Profile", "hero-user"),
    ("/account/playback", "Playback", "hero-play-circle"),
    (
        "/account/email-and-password",
        "Email & password",
        "hero-lock-closed",
    ),
    ("/account/devices", "Devices", "hero-device-phone-mobile"),
    ("/account/this-device", "This device", "hero-tv"),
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

fn toggle_sidebar() {
    let html = document()
        .document_element()
        .expect("a document has its html element");
    let state = match html.get_attribute("data-sidebar").as_deref() {
        Some("collapsed") => "expanded",
        _ => "collapsed",
    };
    html.set_attribute("data-sidebar", state)
        .expect("data-sidebar is a valid attribute name");
}

#[component]
fn NavLink(
    #[prop(into)] to: String,
    #[prop(into)] label: String,
    icon: &'static str,
) -> impl IntoView {
    let pathname = use_location().pathname;
    let path = to.clone();
    // The roots only match themselves; other links match their subpages too.
    let root = matches!(path.as_str(), "/" | "/account" | "/admin");
    let active = Memo::new(move |_| {
        let current = pathname.get();
        current == path || (!root && current.starts_with(&format!("{path}/")))
    });
    let class = move || {
        let state = if active.get() {
            "border-accent bg-surface-2 text-ink"
        } else {
            "border-transparent text-muted hover:bg-surface-2/60 hover:text-ink"
        };
        format!("group flex items-center gap-3 border-l-2 px-3 py-2 text-sm transition {state}")
    };
    view! {
        <a href=to title=label.clone() aria-current=move || active.get().then_some("page") class=class>
            <Icon name=icon class="size-5 shrink-0" />
            <span class="hidden truncate md:inline collapsed:md:hidden">{label.clone()}</span>
        </a>
    }
}

#[component]
fn NavHeading(text: &'static str) -> impl IntoView {
    view! {
        <p class="mt-5 mb-1 hidden px-3 text-xs font-semibold uppercase tracking-wider text-muted/70 md:block collapsed:md:hidden">
            {text}
        </p>
    }
}

fn fixed_links(links: &'static [(&str, &str, &str)]) -> impl IntoView {
    links
        .iter()
        .map(|(to, label, icon)| view! { <NavLink to=*to label=*label icon /> })
        .collect_view()
}

fn library_links(libraries: Vec<Library>) -> impl IntoView {
    (!libraries.is_empty()).then(|| {
        view! {
            <NavHeading text="Libraries" />
            {libraries
                .into_iter()
                .map(|library| {
                    let icon = match library.library_type {
                        LibraryType::Shows => "hero-tv",
                        LibraryType::Movies => "hero-film",
                    };
                    view! { <NavLink to=library_path(library.id) label=library.name icon /> }
                })
                .collect_view()}
        }
    })
}

/// The sidebar's links: the libraries, or in the account pages those.
#[component]
fn Links() -> impl IntoView {
    let me = use_me();
    let changed = use_changes().libraries;
    let libraries = LocalResource::new(move || {
        changed.track();
        api::libraries()
    });
    let pathname = use_location().pathname;
    let in_account = Memo::new(move |_| {
        pathname.with(|path| path.starts_with("/account") || path.starts_with("/admin"))
    });
    move || {
        if in_account.get() {
            view! {
                <NavLink to="/" label="Back to calliope" icon="hero-arrow-left" />
                <NavHeading text="Account" />
                {fixed_links(&ACCOUNT_LINKS)}
                {move || {
                    me.get()
                        .is_some_and(|me| me.role == Role::Admin)
                        .then(|| {
                            view! {
                                <NavHeading text="Admin" />
                                {fixed_links(&ADMIN_LINKS)}
                            }
                        })
                }}
            }
            .into_any()
        } else {
            view! {
                {fixed_links(&BROWSE_LINKS)}
                {move || libraries.get().and_then(Result::ok).map(library_links)}
            }
            .into_any()
        }
    }
}

/// The CSRF token the server put in the page.
fn csrf_token() -> String {
    document()
        .query_selector("meta[name=csrf-token]")
        .expect("the selector is valid")
        .expect("index.html has the token's meta element")
        .unchecked_into::<web_sys::HtmlMetaElement>()
        .content()
}

/// Signs this browser out: a plain form, as that changes the session cookie.
#[component]
pub fn SignOutForm(id: &'static str, children: Children) -> impl IntoView {
    view! {
        <form id=id action="/users/log-out" method="post">
            <input type="hidden" name="_csrf_token" value=csrf_token() />
            {children()}
        </form>
    }
}

#[component]
fn AccountLinks() -> impl IntoView {
    let me = use_me();
    let account = move || {
        me.get().map(|Me { username, .. }| {
            view! {
                <a
                    id="account"
                    href="/account"
                    class="flex items-center gap-3 px-2 py-2 text-sm text-muted transition hover:text-ink"
                    title=format!("{username}: account")
                >
                    <Avatar name=username.clone() size="size-8 text-sm" />
                    <span class="hidden truncate md:inline collapsed:md:hidden">{username.clone()}</span>
                </a>
            }
        })
    };
    view! {
        {account}
        <SignOutForm id="sign-out-form">
            <button
                id="sign-out"
                class="flex w-full cursor-pointer items-center gap-3 px-2 py-2 text-sm text-muted transition hover:text-ink"
                title="Sign out"
            >
                <Icon name="hero-arrow-right-start-on-rectangle" class="size-5 shrink-0 mx-1.5" />
                <span class="hidden md:inline collapsed:md:hidden">"Sign out"</span>
            </button>
        </SignOutForm>
    }
}

/// Goes to the results for what's typed.
#[component]
fn NavSearch() -> impl IntoView {
    let navigate = use_navigate();
    let input = NodeRef::<Input>::new();
    let search = move |event: ev::SubmitEvent| {
        event.prevent_default();
        let input = input.get_untracked().expect("the form has its input");
        navigate(&search_route(&input.value()), NavigateOptions::default());
        input.set_value("");
    };
    view! {
        <form id="nav-search" class="relative w-full max-w-xs" role="search" on:submit=search>
            <Icon
                name="hero-magnifying-glass"
                class="pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2 text-muted"
            />
            <input
                node_ref=input
                type="search"
                name="q"
                placeholder="Search"
                aria-label="Search titles"
                autocomplete="off"
                class="w-full border border-transparent bg-surface-2/70 py-2 pr-3 pl-9 text-sm outline-none transition placeholder:text-muted focus:border-accent focus:bg-surface-2"
            />
        </form>
    }
}

#[component]
pub fn Shell() -> impl IntoView {
    provide_context(Viewer(LocalResource::new(api::me)));

    // A message is about the page it came up on.
    let flash = use_flash();
    let pathname = use_location().pathname;
    Effect::new(move |_| {
        pathname.track();
        flash.clear();
    });

    view! {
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
                    on:click=|_| toggle_sidebar()
                >
                    <img src="/images/calliope-mark.svg" alt="" width="30" height="30" class="shrink-0" />
                    <span class="hidden font-display text-xl tracking-wide md:inline collapsed:md:hidden">
                        "calliope"
                    </span>
                </button>
                <nav class="flex-1 overflow-y-auto px-2 py-2" aria-label="Sections">
                    <Links />
                </nav>
                <div class="border-t border-line px-2 py-2">
                    <AccountLinks />
                </div>
            </aside>
            <div class="flex min-w-0 flex-1 flex-col">
                <header class="relative z-20 flex h-16 items-center justify-end gap-4 px-[clamp(16px,4vw,48px)]">
                    <NavSearch />
                </header>
                <main class="flex-1 pb-16">
                    <Outlet />
                </main>
            </div>
        </div>
        <FlashMessage />
    }
}

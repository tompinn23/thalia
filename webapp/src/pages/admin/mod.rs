//! The admin pages, and what they share: data that keeps itself up to date, what the buttons do
//! with it, tables, and the settings form.

use std::future::Future;
use std::time::Duration;

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;
use leptos_meta::Title;

use crate::api::admin::{Setting, SettingGroup, SettingSource, SettingType};
use crate::api::{self, ApiError, ApiResult};
use crate::components::{Loading, Nothing, PageHeader, Size, Tag, TagKind, Variant, button_class};
use crate::flash::{Flash, use_flash};
use crate::form::{Checkbox, Field, Submitted};
use crate::pages::failed;

pub mod apps;
pub mod health;
pub mod libraries;
pub mod logs;
pub mod metadata;
pub mod playback;
pub mod security;
pub mod server;
pub mod tasks;
pub mod users;

/// The "Admin" heading over a page's sections.
#[component]
fn Admin(title: &'static str, children: Children) -> impl IntoView {
    view! {
        <Title text=title />
        <PageHeader title="Admin" />
        {children()}
    }
}

/// What a page shows, as last read.
struct Live<T: Send + Sync + 'static> {
    data: Signal<T>,
    reload: Callback<()>,
}

impl<T: Send + Sync + 'static> Clone for Live<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Copy for Live<T> {}

/// `view` of what `fetch` gets, once it's there. It's read again `every` so often, and on
/// `reload`; the view stays, so open forms keep what's typed.
fn live<T, Fut>(
    every: Option<Duration>,
    fetch: impl Fn() -> Fut + 'static,
    view: impl Fn(Live<T>) -> AnyView + Send + 'static,
) -> impl IntoView
where
    T: Clone + PartialEq + Send + Sync + 'static,
    Fut: Future<Output = ApiResult<T>> + 'static,
{
    let data = RwSignal::new(None::<T>);
    let error = RwSignal::new(None::<ApiError>);
    let latest = StoredValue::new(0_u32);
    let load = Action::new_local(move |(): &()| {
        let run = latest.get_value() + 1;
        latest.set_value(run);
        let request = fetch();
        async move {
            let answer = request.await;
            // One asked for later knows better.
            if latest.try_get_value() != Some(run) {
                return;
            }
            match answer {
                Ok(new) => {
                    error.set(None);
                    if data.with_untracked(|old| old.as_ref() != Some(&new)) {
                        data.set(Some(new));
                    }
                }
                Err(e) => error.set(Some(e)),
            }
        }
    });
    load.dispatch(());
    if let Some(every) = every {
        let timer = set_interval(
            move || {
                if !load.pending().get_untracked() {
                    load.dispatch(());
                }
            },
            every,
        )
        .expect("a window has timers");
        on_cleanup(move || timer.clear());
    }

    let ready = Memo::new(move |_| data.with(Option::is_some));
    let shown = move || {
        ready.get().then(|| {
            view(Live {
                data: Signal::derive(move || data.get().expect("it was read once")),
                reload: Callback::new(move |()| {
                    load.dispatch(());
                }),
            })
        })
    };
    let trouble = move || match error.get() {
        Some(e) if !ready.get() => failed(&e, "Not found"),
        Some(e) => view! {
            <p id="reload-error" class="mb-4 text-sm text-danger">
                {e.explanation()}
            </p>
        }
        .into_any(),
        None if !ready.get() => view! { <Loading /> }.into_any(),
        None => ().into_any(),
    };
    view! {
        {trouble}
        {shown}
    }
}

/// Makes changes: says when one failed, and has the page read again after it.
#[derive(Clone, Copy)]
struct Actor {
    flash: Flash,
    reload: Callback<()>,
    /// While a change is under way.
    busy: RwSignal<bool>,
}

fn use_actor(reload: Callback<()>) -> Actor {
    Actor {
        flash: use_flash(),
        reload,
        busy: RwSignal::new(false),
    }
}

impl Actor {
    /// `done` is told what came of it, when it worked.
    fn run<T: 'static>(
        self,
        request: impl Future<Output = ApiResult<T>> + 'static,
        done: impl FnOnce(T) + 'static,
    ) {
        self.busy.set(true);
        spawn_local(async move {
            let answer = request.await;
            // The page may be gone by now.
            self.busy.try_set(false);
            match answer {
                Ok(answer) => done(answer),
                Err(error) => self.flash.error(&error),
            }
            self.reload.try_run(());
        });
    }

    /// `run`, saying `message` when it worked.
    fn tell<T: 'static>(
        self,
        message: &'static str,
        request: impl Future<Output = ApiResult<T>> + 'static,
    ) {
        self.run(request, move |_| self.flash.info(message));
    }
}

fn primary() -> String {
    button_class(Variant::Primary, Size::Md)
}

fn ghost(size: Size) -> String {
    button_class(Variant::Ghost, size)
}

fn danger(size: Size) -> String {
    button_class(Variant::Danger, size)
}

/// A text-only button that opens or does something on a card.
fn text_button(active: bool) -> &'static str {
    if active {
        "cursor-pointer transition hover:text-accent text-accent"
    } else {
        "cursor-pointer transition hover:text-accent text-muted"
    }
}

/// Opens the form that adds one, and is gone while that's open.
#[component]
fn AddButton(id: &'static str, text: &'static str, adding: RwSignal<bool>) -> impl IntoView {
    move || {
        (!adding.get()).then(|| {
            view! {
                <button id=id class=primary() on:click=move |_| adding.set(true)>
                    {text}
                </button>
            }
        })
    }
}

const PANEL_CLASS: &str = "mt-4 border-t border-line pt-4";
const LIST_CLASS: &str = "divide-y divide-line border border-line";

/// A table; `children` are its rows.
#[component]
fn Table(
    #[prop(into)] id: String,
    headers: &'static [&'static str],
    children: Children,
) -> impl IntoView {
    view! {
        <div class="overflow-x-auto border border-line bg-surface">
            <table class="w-full text-left text-sm [&_th]:px-3 [&_th]:py-2 [&_th]:text-xs [&_th]:uppercase [&_th]:tracking-wide [&_th]:text-muted [&_td]:border-t [&_td]:border-line [&_td]:px-3 [&_td]:py-2">
                <thead>
                    <tr>{headers.iter().map(|header| view! { <th>{*header}</th> }).collect_view()}</tr>
                </thead>
                <tbody id=id>{children()}</tbody>
            </table>
        </div>
    }
}

/// `items` in cards that stay as they are when the list is read again: each gets its id and a
/// signal of what's new about it.
fn cards<T: Clone + PartialEq + Send + Sync + 'static>(
    items: Signal<Vec<T>>,
    id: fn(&T) -> i64,
    card: impl Fn(i64, Memo<T>) -> AnyView + Clone + Send + 'static,
) -> impl IntoView {
    let ids = Memo::new(move |_| items.with(|items| items.iter().map(id).collect::<Vec<_>>()));
    view! {
        <For
            each=move || ids.get()
            key=|id| *id
            children=move |wanted| {
                let item = Memo::new(move |before: Option<&T>| {
                    items
                        .with(|items| items.iter().find(|item| id(item) == wanted).cloned())
                        // Deleted: this card goes too.
                        .or_else(|| before.cloned())
                        .expect("a card is made for an item in the list")
                });
                card(wanted, item)
            }
        />
    }
}

// ---- settings ----

fn field_id(setting: &Setting) -> String {
    format!("setting-{}", setting.key)
}

#[component]
fn SettingField(setting: Setting) -> impl IntoView {
    let locked = setting.source == SettingSource::Locked;
    let field = if setting.setting_type == SettingType::Bool {
        let checked = setting.value.as_ref().or(setting.default_value.as_ref());
        view! {
            <Checkbox
                id=field_id(&setting)
                name=setting.key.clone()
                label=setting.label.clone()
                checked=checked.is_some_and(|value| value == "true")
                disabled=locked
            />
        }
        .into_any()
    } else {
        let kind = match setting.setting_type {
            SettingType::Int => "number",
            _ => "text",
        };
        view! {
            <Field
                id=field_id(&setting)
                name=setting.key.clone()
                label=setting.label.clone()
                kind
                value=setting.value.clone().unwrap_or_default()
                placeholder=setting.default_value.clone().unwrap_or_default()
                min=setting.min
                max=setting.max
                disabled=locked
            />
        }
        .into_any()
    };
    let tags = [
        (locked, TagKind::Plain, "Set at startup"),
        (setting.pending_restart, TagKind::Accent, "Restart needed"),
        (
            setting.restart && !setting.pending_restart && !locked,
            TagKind::Plain,
            "Applies after a restart",
        ),
    ]
    .into_iter()
    .filter(|(shown, ..)| *shown)
    .map(|(_, kind, text)| view! { <Tag text kind /> })
    .collect_view();
    view! {
        <div class="mb-3" title=setting.help>
            {field}
            <div class="-mt-1 flex gap-2">{tags}</div>
        </div>
    }
}

/// What the submitted form asks of `setting`: None to leave it, Some(None) to go back to the
/// default, Some(Some) to set it.
fn change(setting: &Setting, form: &Submitted) -> Option<Option<String>> {
    if setting.source == SettingSource::Locked {
        return None;
    }
    if setting.setting_type == SettingType::Bool {
        let new = form.ticked(&setting.key).to_string();
        let old = setting.value.as_ref().or(setting.default_value.as_ref());
        return (old != Some(&new)).then_some(Some(new));
    }
    let new = form.filled(&setting.key);
    (new != setting.value).then_some(new)
}

/// Edits these groups' settings, but for the one with the key `except`.
#[component]
fn SettingsForm(
    id: &'static str,
    settings: Live<Vec<Setting>>,
    groups: &'static [SettingGroup],
    #[prop(optional)] except: Option<&'static str>,
) -> impl IntoView {
    let flash = use_flash();
    let shown = Memo::new(move |_| {
        settings.data.with(|all| {
            all.iter()
                .filter(|s| groups.contains(&s.group) && except != Some(s.key.as_str()))
                .cloned()
                .collect::<Vec<_>>()
        })
    });
    let save = Action::new_local(move |changes: &Vec<(String, String, Option<String>)>| {
        let changes = changes.clone();
        async move {
            let mut problems = vec![];
            for (key, label, value) in changes {
                if let Err(error) = api::admin::save_setting(&key, value.as_deref()).await {
                    problems.push(format!("{label}: {}", error.explanation()));
                }
            }
            if problems.is_empty() {
                flash.info("Saved.");
            } else {
                flash.problem(problems.join(" "));
            }
            settings.reload.try_run(());
        }
    });
    let submit = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let changes = shown.with_untracked(|shown| {
            shown
                .iter()
                .filter_map(|s| Some((s.key.clone(), s.label.clone(), change(s, &form)?)))
                .collect()
        });
        save.dispatch(changes);
    };
    move || {
        let settings = shown.get();
        if settings.is_empty() {
            return view! { <Nothing id="no-settings" text="No settings." /> }.into_any();
        }
        view! {
            <form id=id class="border border-line bg-surface p-5" on:submit=submit>
                {settings
                    .into_iter()
                    .map(|setting| view! { <SettingField setting /> })
                    .collect_view()}
                <button class=primary() disabled=save.pending()>
                    "Save"
                </button>
            </form>
        }
        .into_any()
    }
}

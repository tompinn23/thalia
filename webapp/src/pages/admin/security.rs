//! Security policy settings, signing keys, and the audit log.

use std::collections::HashSet;

use leptos::prelude::*;

use super::{Admin, SettingsForm, Table, danger, ghost, live, use_actor};
use crate::api::admin::{self, AuditEvent, SettingGroup, SigningKey};
use crate::components::{Nothing, Section, Size, Tag, TagKind, confirm};
use crate::flash::use_flash;
use crate::format::since;

const AUDIT_PAGE: usize = 50;

#[component]
pub fn SecurityPage() -> impl IntoView {
    let policy = live(None, admin::settings, |settings| {
        view! {
            <SettingsForm id="security-settings" settings groups=&[SettingGroup::Security] />
        }
        .into_any()
    });
    view! {
        <Admin title="Security">
            <Section id="policy" title="Policy">
                {policy}
            </Section>
            {live(
                None,
                admin::keys,
                |live| {
                    view! { <Keys keys=live.data reload=live.reload /> }.into_any()
                },
            )}
            <Audit />
        </Admin>
    }
}

fn key_state(key: &SigningKey) -> (&'static str, TagKind) {
    let now = js_sys::Date::now();
    match &key.retired_at {
        Some(at) if js_sys::Date::parse(at) <= now => ("retired", TagKind::Plain),
        Some(_) => ("retiring", TagKind::Plain),
        None if js_sys::Date::parse(&key.activates_at) > now => ("pending", TagKind::Accent),
        None => ("signing", TagKind::Plain),
    }
}

#[component]
fn Keys(keys: Signal<Vec<SigningKey>>, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let rotate = move |_| {
        if confirm("Rotate keys? The new key signs in a few minutes; nobody is signed out.") {
            actor.tell("Keys rotated.", admin::rotate_keys(false));
        }
    };
    let rotate_now = move |_| {
        if confirm("Sign everyone out, you included?") {
            actor.tell("Keys rotated.", admin::rotate_keys(true));
        }
    };
    let actions = view! {
        <button id="rotate-keys" class=ghost(Size::Md) disabled=actor.busy on:click=rotate>
            "Rotate"
        </button>
        <button id="rotate-keys-now" class=danger(Size::Md) disabled=actor.busy on:click=rotate_now>
            "Rotate now, revoke all"
        </button>
    };
    let table = move || {
        let keys = keys.get();
        if keys.is_empty() {
            return view! { <Nothing id="no-keys" text="No keys yet." /> }.into_any();
        }
        let rows = keys
            .into_iter()
            .map(|key| {
                let (state, kind) = key_state(&key);
                let short: String = key.kid.chars().take(16).collect();
                view! {
                    <tr>
                        <td>
                            <code>{short}</code>
                        </td>
                        <td>
                            <Tag text=state kind />
                        </td>
                        <td>{since(&key.created_at)}</td>
                        <td>{since(&key.activates_at)}</td>
                        <td>{key.retired_at.as_deref().map(since)}</td>
                    </tr>
                }
            })
            .collect_view();
        view! {
            <Table id="key-table" headers=&["Key", "State", "Published", "Signs from", "Retires"]>
                {rows}
            </Table>
        }
        .into_any()
    };
    view! {
        <Section id="keys" title="Signing keys" actions=actions.into_any()>
            {table}
        </Section>
    }
}

fn audit_row(event: AuditEvent) -> impl IntoView {
    let account = event
        .username
        .or_else(|| event.user_id.map(|id| format!("#{id}")))
        .unwrap_or_else(|| "–".to_string());
    let actor = event
        .actor_id
        .filter(|actor| Some(*actor) != event.user_id)
        .map(|actor| view! { <span class="text-muted">{format!(" by #{actor}")}</span> });
    view! {
        <tr id=format!("events-{}", event.id) class=("text-danger", event.alarming)>
            <td>{since(&event.at)}</td>
            <td>{event.event_type.replace('_', " ")}</td>
            <td>{account} {actor}</td>
            <td>
                <code>{event.ip.unwrap_or_else(|| "–".to_string())}</code>
            </td>
            <td class="text-muted">{event.detail}</td>
        </tr>
    }
}

#[component]
fn Audit() -> impl IntoView {
    let flash = use_flash();
    let events = RwSignal::new(Vec::<AuditEvent>::new());
    let total = RwSignal::new(None::<usize>);
    let problems_only = RwSignal::new(false);
    let load = Action::new_local(move |(): &()| {
        let offset = events.with_untracked(Vec::len);
        async move {
            match admin::audit(offset, AUDIT_PAGE).await {
                Ok(page) => {
                    events.update(|events| {
                        // New events push ones shown already into this page.
                        let seen: HashSet<i64> = events.iter().map(|e| e.id).collect();
                        events.extend(page.items.into_iter().filter(|e| !seen.contains(&e.id)));
                    });
                    total.set(Some(page.total));
                }
                Err(error) => flash.error(&error),
            }
        }
    });
    load.dispatch(());

    let rows = move || {
        let shown: Vec<_> = events.with(|events| {
            events
                .iter()
                .filter(|e| e.alarming || !problems_only.get())
                .cloned()
                .collect()
        });
        if shown.is_empty() && total.get().is_some() {
            return view! {
                <tr id="audit-empty">
                    <td colspan="5" class="py-6 text-center text-muted">
                        "Nothing to show."
                    </td>
                </tr>
            }
            .into_any();
        }
        shown.into_iter().map(audit_row).collect_view().into_any()
    };
    let more = move || {
        let older = total.get()?.saturating_sub(events.with(Vec::len));
        (older > 0).then(|| {
            view! {
                <button
                    id="audit-more"
                    class=ghost(Size::Md)
                    disabled=load.pending()
                    on:click=move |_| {
                        load.dispatch(());
                    }
                >
                    {format!("Load more ({older} older)")}
                </button>
            }
        })
    };
    let filter = view! {
        <label class="flex items-center gap-2 text-sm">
            <input
                type="checkbox"
                id="audit-problems"
                class="size-4 accent-accent"
                on:change=move |event| problems_only.set(event_target_checked(&event))
            />
            "Problems only"
        </label>
    };
    view! {
        <Section id="audit" title="Audit log" actions=filter.into_any()>
            <Table id="audit-events" headers=&["When", "Event", "Account", "IP", "Detail"]>
                {rows}
            </Table>
            {more}
        </Section>
    }
}

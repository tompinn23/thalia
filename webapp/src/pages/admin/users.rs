//! Accounts: add them, change role, switch off, set passwords, see and end their sign-ins,
//! delete.

use leptos::ev;
use leptos::prelude::*;
use leptos::task::spawn_local;

use super::{
    Actor, AddButton, Admin, LIST_CLASS, Live, PANEL_CLASS, cards, danger, ghost, live, primary,
    use_actor,
};
use crate::api::admin::{self, NewUser, User, UserChanges};
use crate::api::{Device, Role};
use crate::components::{
    Avatar, Card, FIELD_CLASS, LABEL_CLASS, Loading, Section, Size, Tag, TagKind, confirm,
};
use crate::form::{Field, Select, Submitted};
use crate::format::since;
use crate::shell::use_me;

const ROLES: &[(&str, &str)] = &[("User", "user"), ("Admin", "admin")];

fn role_value(role: Role) -> &'static str {
    match role {
        Role::Admin => "admin",
        Role::User => "user",
    }
}

fn role_of(value: &str) -> Role {
    match value {
        "admin" => Role::Admin,
        _ => Role::User,
    }
}

#[component]
pub fn UsersPage() -> impl IntoView {
    let page = live(None, admin::users, |live| {
        view! { <Users live /> }.into_any()
    });
    view! { <Admin title="Users">{page}</Admin> }
}

#[component]
fn Users(live: Live<Vec<User>>) -> impl IntoView {
    let adding = RwSignal::new(false);
    let actions = view! { <AddButton id="add-user" text="Add user" adding /> };
    let add = move || {
        adding
            .get()
            .then(|| view! { <AddUser adding reload=live.reload /> })
    };
    let list = cards(
        live.data,
        |user| user.id,
        move |id, user| view! { <UserCard id user reload=live.reload /> }.into_any(),
    );
    view! {
        <Section id="users" title="Users" actions=actions.into_any()>
            {add}
            {list}
        </Section>
    }
}

#[component]
fn AddUser(adding: RwSignal<bool>, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let submit = move |event: ev::SubmitEvent| {
        let form = Submitted::of(&event);
        let new = NewUser {
            username: form.text("username"),
            password: form.text("password"),
            role: role_of(&form.text("role")),
        };
        actor.run(async move { admin::create_user(&new).await }, move |()| {
            adding.try_set(false);
            actor.flash.info("User added.");
        });
    };
    view! {
        <Card id="add-user-card">
            <h3 class="mb-4 font-semibold">"New user"</h3>
            <form id="add-user-form" on:submit=submit>
                <div class="grid gap-x-4 sm:grid-cols-3">
                    <Field id="user_username" name="username" label="Username" required=true />
                    <Field
                        id="user_password"
                        name="password"
                        label="Password"
                        kind="password"
                        autocomplete="new-password"
                        required=true
                    />
                    <Select id="user_role" name="role" label="Role" choices=ROLES selected="user" />
                </div>
                <div class="flex gap-2">
                    <button class=primary() disabled=actor.busy>
                        "Add user"
                    </button>
                    <button type="button" class=ghost(Size::Md) on:click=move |_| adding.set(false)>
                        "Cancel"
                    </button>
                </div>
            </form>
        </Card>
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Password,
    Devices,
}

#[component]
fn RoleSelect(id: i64, role: Memo<Role>, actor: Actor) -> impl IntoView {
    let change = move |event: ev::Event| {
        let select = event_target::<web_sys::HtmlSelectElement>(&event);
        let changes = UserChanges {
            role: Some(role_of(&select.value())),
            ..Default::default()
        };
        spawn_local(async move {
            match admin::update_user(id, &changes).await {
                Ok(()) => actor.flash.info("Role changed."),
                Err(error) => {
                    actor.flash.error(&error);
                    if let Some(role) = role.try_get_untracked() {
                        select.set_value(role_value(role));
                    }
                }
            }
            actor.reload.try_run(());
        });
    };
    let options = ROLES
        .iter()
        .map(|(label, value)| view! { <option value=*value>{*label}</option> })
        .collect_view();
    view! {
        <label>
            <span class=LABEL_CLASS>"Role"</span>
            <select
                id=format!("role-select-{id}")
                class=FIELD_CLASS
                prop:value=move || role_value(role.get())
                on:change=change
            >
                {options}
            </select>
        </label>
    }
}

#[component]
fn UserCard(id: i64, user: Memo<User>, reload: Callback<()>) -> impl IntoView {
    let actor = use_actor(reload);
    let me = use_me();
    let is_me = Memo::new(move |_| me.get().is_some_and(|me| me.id == id));
    let open = RwSignal::new(None::<Panel>);
    let role = Memo::new(move |_| user.with(|u| u.role));
    let disabled = Memo::new(move |_| user.with(|u| u.disabled));
    let username = user.with_untracked(|u| u.username.clone());
    let joined = user.with_untracked(|u| format!("Joined {}", since(&u.created_at)));

    let tags = move || {
        [
            (is_me.get(), TagKind::Plain, "you"),
            (role.get() == Role::Admin, TagKind::Accent, "admin"),
            (disabled.get(), TagKind::Danger, "disabled"),
        ]
        .into_iter()
        .filter(|(shown, ..)| *shown)
        .map(|(_, kind, text)| view! { <Tag text kind /> })
        .collect_view()
    };
    let toggle = move |panel| {
        open.update(|open| *open = (*open != Some(panel)).then_some(panel));
    };
    let switch = move |_| {
        let new = !disabled.get_untracked();
        if !new || confirm("Disable and sign out?") {
            let changes = UserChanges {
                disabled: Some(new),
                ..Default::default()
            };
            actor.tell(
                "Saved.",
                async move { admin::update_user(id, &changes).await },
            );
        }
    };
    let sign_out = move |_| {
        if confirm("Sign out everywhere?") {
            actor.tell("Signed out everywhere.", admin::sign_out_user(id));
        }
    };
    let question = format!("Delete {username}?");
    let delete = move |_| {
        if confirm(&question) {
            actor.tell("Deleted.", admin::delete_user(id));
        }
    };
    let set_password = move |event: ev::SubmitEvent| {
        let changes = UserChanges {
            password: Some(Submitted::of(&event).text("password")),
            ..Default::default()
        };
        actor.run(
            async move { admin::update_user(id, &changes).await },
            move |()| {
                open.try_set(None);
                actor
                    .flash
                    .info("Password set. They're signed out everywhere.");
            },
        );
    };
    let password_label = format!("New password for {username}");
    let panel = move || match open.get() {
        Some(Panel::Password) => view! {
            <form
                id=format!("password-{id}")
                class=format!("flex items-end gap-2 {PANEL_CLASS}")
                on:submit=set_password
            >
                <Field
                    id=format!("password-input-{id}")
                    name="password"
                    label=password_label.clone()
                    kind="password"
                    autocomplete="new-password"
                    required=true
                />
                <button class=format!("mb-3 {}", primary()) disabled=actor.busy>
                    "Set password"
                </button>
            </form>
        }
        .into_any(),
        Some(Panel::Devices) => view! { <Devices user_id=id actor /> }.into_any(),
        None => ().into_any(),
    };
    view! {
        <Card id=format!("user-{id}") muted=disabled>
            <header class="flex flex-wrap items-center justify-between gap-4">
                <div class="flex items-center gap-3">
                    <Avatar name=username.clone() size="size-10" />
                    <div>
                        <h3 class="flex flex-wrap items-center gap-2 font-semibold">
                            {username} {tags}
                        </h3>
                        <p class="text-sm text-muted">{joined}</p>
                    </div>
                </div>
                <RoleSelect id role actor />
            </header>
            <div class="mt-4 flex flex-wrap items-center gap-2 text-sm">
                <button
                    id=format!("set-password-{id}")
                    class=ghost(Size::Sm)
                    on:click=move |_| toggle(Panel::Password)
                >
                    "Set password"
                </button>
                <button
                    id=format!("devices-{id}")
                    class=ghost(Size::Sm)
                    on:click=move |_| toggle(Panel::Devices)
                >
                    "Devices & sign-ins"
                </button>
                <span class="flex-1"></span>
                <button id=format!("disable-{id}") class=ghost(Size::Sm) on:click=switch>
                    {move || if disabled.get() { "Enable" } else { "Disable" }}
                </button>
                <button id=format!("sign-out-{id}") class=ghost(Size::Sm) on:click=sign_out>
                    "Sign out everywhere"
                </button>
                <button
                    id=format!("delete-user-{id}")
                    class=danger(Size::Sm)
                    disabled=is_me
                    on:click=delete
                >
                    "Delete"
                </button>
            </div>
            {panel}
        </Card>
    }
}

#[component]
fn Devices(user_id: i64, actor: Actor) -> impl IntoView {
    let devices = LocalResource::new(move || admin::user_devices(user_id));
    let row = move |device: Device| {
        let detail = format!(
            "{} · last used {}",
            device.client_name,
            since(&device.last_used)
        );
        let id = device.id;
        let sign_out = move |_| {
            let id = id.clone();
            actor.run(
                async move { admin::sign_out_user_device(user_id, &id).await },
                move |()| {
                    actor.flash.info("Signed out.");
                    devices.refetch();
                },
            );
        };
        view! {
            <li class="flex items-center justify-between px-3 py-2">
                <div>
                    <p class="text-sm font-semibold">
                        {device.device.unwrap_or_else(|| "Unknown device".to_string())}
                    </p>
                    <p class="text-xs text-muted">{detail}</p>
                </div>
                <button class=ghost(Size::Sm) on:click=sign_out>
                    "Sign out"
                </button>
            </li>
        }
    };
    let list = move || match devices.get() {
        None => view! { <Loading /> }.into_any(),
        Some(Err(error)) => {
            view! { <p class="text-sm text-danger">{error.explanation()}</p> }.into_any()
        }
        Some(Ok(devices)) if devices.is_empty() => {
            view! { <p class="text-sm text-muted">"No devices."</p> }.into_any()
        }
        Some(Ok(devices)) => view! {
            <ul class=LIST_CLASS>{devices.into_iter().map(row).collect_view()}</ul>
        }
        .into_any(),
    };
    view! {
        <div id=format!("user-{user_id}-devices") class=PANEL_CLASS>
            {list}
        </div>
    }
}

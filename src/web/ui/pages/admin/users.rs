//! Accounts: add them, change role, switch off, set passwords, see and end their sign-ins,
//! delete.

use lv::{Event, Rendered, ViewResult, html, keyed};
use serde::{Deserialize, Serialize};

use super::{admin, danger, ghost, primary};
use crate::db::models::User;
use crate::users::{Device, NewAccount, Role, UserChanges, UsersError};
use crate::web::ui::components::{
    CardKind, Input, Size, TagKind, avatar, card, choice, empty, meta, section, select, tag,
};
use crate::web::ui::helpers::ago;
use crate::web::ui::session::{Access, Viewer};
use crate::web::ui::view::{Cx, Go, Loaded, Page};

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Panel {
    Password,
    Devices,
}

#[derive(Deserialize)]
pub struct AddForm {
    username: String,
    password: String,
    role: Role,
}

#[derive(Deserialize)]
pub struct RoleForm {
    user_id: i64,
    role: Role,
}

#[derive(Deserialize)]
pub struct PasswordForm {
    user_id: i64,
    password: String,
}

#[derive(Event)]
pub enum UsersEvent {
    ShowAdd,
    HideAdd,
    #[event(form)]
    Create(AddForm),
    TogglePanel {
        id: i64,
        panel: Panel,
    },
    #[event(form)]
    SetRole(RoleForm),
    SetDisabled {
        id: i64,
        disabled: bool,
    },
    #[event(form)]
    SetPassword(PasswordForm),
    SignOutEverywhere {
        id: i64,
    },
    SignOutDevice {
        device: String,
    },
    Delete {
        id: i64,
    },
}

pub struct Users {
    users: Vec<User>,
    adding: bool,
    panel: Option<(i64, Panel)>,
    /// Of the user whose devices are open.
    devices: Vec<Device>,
}

fn roles() -> [crate::web::ui::components::Choice; 2] {
    [choice("User", "user"), choice("Admin", "admin")]
}

fn add_card() -> Rendered {
    let content = html! {
        <h3 class="mb-4 font-semibold">"New user"</h3>
        <form id="add-user-form" phx-submit={UsersEvent::CREATE}>
            <div class="grid gap-x-4 sm:grid-cols-3">
                {Input {
                    id: "user_username",
                    name: "username",
                    label: Some("Username"),
                    autocomplete: Some("off"),
                    required: true,
                    ..Default::default()
                }
                .render()}
                {Input {
                    id: "user_password",
                    name: "password",
                    kind: "password",
                    label: Some("Password"),
                    autocomplete: Some("new-password"),
                    required: true,
                    ..Default::default()
                }
                .render()}
                {select("user_role", "role", Some("Role"), &roles(), "user", None)}
            </div>
            <div class="flex gap-2">
                <button class={primary()} phx-disable-with="Adding…">"Add user"</button>
                <button type="button" class={ghost(Size::Md)} phx-click={UsersEvent::HideAdd}>"Cancel"</button>
            </div>
        </form>
    };
    card(Some("add-user-card"), CardKind::Normal, content)
}

fn device_list(devices: &[Device]) -> Rendered {
    if devices.is_empty() {
        return meta("No devices.");
    }
    let rows = keyed(
        devices,
        |device| device.id.clone(),
        |device| {
            let used = device
                .last_used_at
                .map_or_else(|| "–".to_string(), |at| ago(at.0));
            html! {
                <li class="flex items-center justify-between px-3 py-2">
                    <div>
                        <p class="text-sm font-semibold">{device.device.as_deref().unwrap_or("Unknown device")}</p>
                        <p class="text-xs text-muted">{format!("{} · last used {used}", device.client_name)}</p>
                    </div>
                    <button class={ghost(Size::Sm)} phx-click={UsersEvent::SignOutDevice { device: device.id.clone() }}>
                        "Sign out"
                    </button>
                </li>
            }
        },
    );
    html! { <ul class="divide-y divide-line border border-line">{rows}</ul> }
}

impl Users {
    fn user_card(&self, user: &User, viewer: &Viewer) -> Rendered {
        let id = user.id;
        let me = id == viewer.user.id;
        let you = me.then(|| tag(TagKind::Plain, "you"));
        let is_admin = user.is_admin().then(|| tag(TagKind::Accent, "admin"));
        let disabled = user.disabled.then(|| tag(TagKind::Danger, "disabled"));
        let panel = match self.panel {
            Some((open, Panel::Password)) if open == id => Some(html! {
                <form id={format!("password-{id}")} phx-submit={UsersEvent::SET_PASSWORD} class="mt-4 flex items-end gap-2 border-t border-line pt-4">
                    <input type="hidden" name="user_id" value={id}>
                    {Input {
                        id: &format!("password-input-{id}"),
                        name: "password",
                        kind: "password",
                        label: Some(&format!("New password for {}", user.username)),
                        autocomplete: Some("new-password"),
                        required: true,
                        ..Default::default()
                    }
                    .render()}
                    <button class={format!("mb-3 {}", primary())}>"Set password"</button>
                </form>
            }),
            Some((open, Panel::Devices)) if open == id => Some(html! {
                <div class="mt-4 border-t border-line pt-4">{device_list(&self.devices)}</div>
            }),
            _ => None,
        };
        let content = html! {
            <header class="flex flex-wrap items-center justify-between gap-4">
                <div class="flex items-center gap-3">
                    {avatar(&user.username, "size-10")}
                    <div>
                        <h3 class="flex flex-wrap items-center gap-2 font-semibold">
                            {user.username.as_str()}
                            {you}
                            {is_admin}
                            {disabled}
                        </h3>
                        {meta(format!("Joined {}", ago(user.inserted_at.0)))}
                    </div>
                </div>
                <form id={format!("role-{id}")} phx-change={UsersEvent::SET_ROLE}>
                    <input type="hidden" name="user_id" value={id}>
                    {select(&format!("role-select-{id}"), "role", Some("Role"), &roles(), &user.role, None)}
                </form>
            </header>
            <div class="mt-4 flex flex-wrap items-center gap-2 text-sm">
                <button class={ghost(Size::Sm)} phx-click={UsersEvent::TogglePanel { id, panel: Panel::Password }}>
                    "Set password"
                </button>
                <button class={ghost(Size::Sm)} phx-click={UsersEvent::TogglePanel { id, panel: Panel::Devices }}>
                    "Devices & sign-ins"
                </button>
                <span class="flex-1"></span>
                <button
                    id={format!("disable-{id}")}
                    class={ghost(Size::Sm)}
                    phx-click={UsersEvent::SetDisabled { id, disabled: !user.disabled }}
                    data-confirm={(!user.disabled).then_some("Disable and sign out?")}
                >
                    {if user.disabled { "Enable" } else { "Disable" }}
                </button>
                <button
                    class={ghost(Size::Sm)}
                    phx-click={UsersEvent::SignOutEverywhere { id }}
                    data-confirm="Sign out everywhere?"
                >
                    "Sign out everywhere"
                </button>
                <button
                    id={format!("delete-user-{id}")}
                    class={danger(Size::Sm)}
                    phx-click={UsersEvent::Delete { id }}
                    disabled={me}
                    title={me.then_some("You can't delete your own account here")}
                    data-confirm={format!("Delete {}?", user.username)}
                >
                    "Delete"
                </button>
            </div>
            {panel}
        };
        let kind = if user.disabled {
            CardKind::Muted
        } else {
            CardKind::Normal
        };
        card(Some(&format!("user-{id}")), kind, content)
    }
}

/// Reports how a change to an account went.
fn report<T>(cx: &mut Cx<'_>, result: Result<T, UsersError>, message: &str) -> ViewResult<()> {
    match result {
        Ok(_) => cx.flash.info(message),
        Err(error @ UsersError::Db(_)) => return Err(error.into()),
        Err(error) => cx.flash.error(error),
    }
    Ok(())
}

impl Page for Users {
    type Params = ();
    type Event = UsersEvent;
    const ACCESS: Access = Access::Admin;

    async fn load(cx: &mut Cx<'_>, _params: ()) -> ViewResult<Loaded<Self>> {
        Ok(Loaded::Show(Users {
            users: cx.app.users.list_users().await?,
            adding: false,
            panel: None,
            devices: vec![],
        }))
    }

    async fn handle(mut self, cx: &mut Cx<'_>, event: UsersEvent) -> ViewResult<(Self, Go)> {
        let users = &cx.app.users;
        let scope = cx.viewer.scope();
        match event {
            UsersEvent::ShowAdd => self.adding = true,
            UsersEvent::HideAdd => self.adding = false,
            UsersEvent::Create(form) => {
                let account = NewAccount {
                    username: form.username,
                    password: form.password,
                };
                match users.create_user(&scope, &account, form.role).await {
                    Ok(_) => self.adding = false,
                    Err(error @ UsersError::Db(_)) => return Err(error.into()),
                    Err(error) => cx.flash.error(error),
                }
            }
            UsersEvent::TogglePanel { id, panel } => {
                if self.panel == Some((id, panel)) {
                    self.panel = None;
                } else {
                    if panel == Panel::Devices {
                        self.devices = users.list_devices(id).await?;
                    }
                    self.panel = Some((id, panel));
                }
            }
            UsersEvent::SetRole(form) => {
                let changes = UserChanges {
                    role: Some(form.role),
                    disabled: None,
                    password: None,
                };
                let result = users.update_user(&scope, form.user_id, &changes).await;
                report(cx, result, "Role changed.")?;
            }
            UsersEvent::SetDisabled { id, disabled } => {
                let changes = UserChanges {
                    role: None,
                    disabled: Some(disabled),
                    password: None,
                };
                let result = users.update_user(&scope, id, &changes).await;
                report(cx, result, "Saved.")?;
            }
            UsersEvent::SetPassword(form) => {
                self.panel = None;
                let changes = UserChanges {
                    role: None,
                    disabled: None,
                    password: Some(form.password),
                };
                let result = users.update_user(&scope, form.user_id, &changes).await;
                report(cx, result, "Password set. They're signed out everywhere.")?;
            }
            UsersEvent::SignOutEverywhere { id } => {
                let result = users.sign_out_everywhere(&scope, id).await;
                report(cx, result, "Signed out everywhere.")?;
            }
            UsersEvent::SignOutDevice { device } => {
                self.panel = None;
                let result = users.sign_out_device(&scope, &device).await;
                report(cx, result, "Signed out.")?;
            }
            UsersEvent::Delete { id } => {
                let result = users.delete_user(&scope, id).await;
                report(cx, result, "Deleted.")?;
            }
        }
        self.users = cx.app.users.list_users().await?;
        Ok((self, Go::Stay))
    }

    fn title(&self) -> String {
        "Users".into()
    }

    fn path(&self) -> String {
        "/admin/users".into()
    }

    fn render(&self, viewer: &Viewer) -> Rendered {
        let actions = (!self.adding).then(|| {
            html! {
                <button id="add-user" class={primary()} phx-click={UsersEvent::ShowAdd}>"Add user"</button>
            }
        });
        let add = self.adding.then(add_card);
        let none = self
            .users
            .is_empty()
            .then(|| empty("no-users", "No accounts to show yet."));
        let cards = keyed(
            &self.users,
            |user| user.id,
            |user| self.user_card(user, viewer),
        );
        let content = html! { {add} {none} {cards} };
        admin(section("users", "Users", actions, content))
    }
}

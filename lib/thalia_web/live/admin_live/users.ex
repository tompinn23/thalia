defmodule ThaliaWeb.AdminLive.Users do
  @moduledoc """
  Accounts (admin): add them, change role, switch off, set passwords, see
  and end their sign-ins, delete.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Users

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="users" title="Users">
        <:actions>
          <.button :if={!@add_form} id="add-user" variant="primary" phx-click="show_add">
            Add user
          </.button>
        </:actions>

        <.admin_card :if={@add_form} id="add-user-card">
          <h3 class="mb-4 font-semibold">New user</h3>
          <.form for={@add_form} id="add-user-form" phx-submit="create">
            <div class="grid gap-x-4 sm:grid-cols-3">
              <.input field={@add_form[:username]} label="Username" autocomplete="off" required />
              <.input
                field={@add_form[:password]}
                type="password"
                label="Password"
                autocomplete="new-password"
                required
              />
              <.input
                field={@add_form[:role]}
                type="select"
                label="Role"
                options={[{"User", "user"}, {"Admin", "admin"}]}
              />
            </div>
            <div class="flex gap-2">
              <.button variant="primary" phx-disable-with="Adding…">Add user</.button>
              <.button type="button" variant="ghost" phx-click="hide_add">Cancel</.button>
            </div>
          </.form>
        </.admin_card>

        <.empty :if={@users == []} id="no-users">No accounts to show yet.</.empty>

        <.admin_card :for={user <- @users} id={"user-#{user.id}"} muted={user.disabled}>
          <% self? = user.id == @current_scope.user.id %>
          <header class="flex flex-wrap items-center justify-between gap-4">
            <div class="flex items-center gap-3">
              <.avatar name={user.username} class="size-10" />
              <div>
                <h3 class="flex flex-wrap items-center gap-2 font-semibold">
                  {user.username}
                  <.tag :if={self?}>you</.tag>
                  <.tag :if={user.role == "admin"} variant="accent">admin</.tag>
                  <.tag :if={user.disabled} variant="danger">disabled</.tag>
                </h3>
                <.meta>Joined {ago(user.inserted_at)}</.meta>
              </div>
            </div>
            <.form for={%{}} as={:user} id={"role-#{user.id}"} phx-change="set_role">
              <input type="hidden" name="user_id" value={user.id} />
              <.input
                type="select"
                name="user[role]"
                id={"role-select-#{user.id}"}
                label="Role"
                options={[{"User", "user"}, {"Admin", "admin"}]}
                value={user.role}
              />
            </.form>
          </header>

          <div class="mt-4 flex flex-wrap items-center gap-2 text-sm">
            <.button
              variant="ghost"
              size="sm"
              phx-click="toggle_panel"
              phx-value-id={user.id}
              phx-value-panel="password"
            >
              Set password
            </.button>
            <.button
              variant="ghost"
              size="sm"
              phx-click="toggle_panel"
              phx-value-id={user.id}
              phx-value-panel="devices"
            >
              Devices & sign-ins
            </.button>
            <span class="flex-1" />
            <.button
              variant="ghost"
              size="sm"
              phx-click="update"
              phx-value-id={user.id}
              phx-value-disabled={to_string(!user.disabled)}
              data-confirm={!user.disabled && "Disable and sign out?"}
            >
              {if user.disabled, do: "Enable", else: "Disable"}
            </.button>
            <.button
              variant="ghost"
              size="sm"
              phx-click="sign_out_everywhere"
              phx-value-id={user.id}
              data-confirm="Sign out everywhere?"
            >
              Sign out everywhere
            </.button>
            <.button
              variant="danger"
              size="sm"
              phx-click="delete"
              phx-value-id={user.id}
              disabled={self?}
              title={self? && "You can't delete your own account here"}
              data-confirm={"Delete #{user.username}?"}
            >
              Delete
            </.button>
          </div>

          <.form
            :if={@panel == {user.id, :password}}
            for={%{}}
            as={:password}
            id={"password-#{user.id}"}
            phx-submit="set_password"
            class="mt-4 flex items-end gap-2 border-t border-line pt-4"
          >
            <input type="hidden" name="user_id" value={user.id} />
            <.input
              type="password"
              name="password[password]"
              id={"password-input-#{user.id}"}
              value=""
              label={"New password for #{user.username}"}
              autocomplete="new-password"
              required
            />
            <.button variant="primary" class="mb-3">Set password</.button>
          </.form>

          <div :if={@panel == {user.id, :devices}} class="mt-4 border-t border-line pt-4">
            <.meta :if={@devices == []}>No devices.</.meta>
            <ul :if={@devices != []} class="divide-y divide-line border border-line">
              <li :for={device <- @devices} class="flex items-center justify-between px-3 py-2">
                <div>
                  <p class="text-sm font-semibold">{device.device || "Unknown device"}</p>
                  <.meta class="text-xs">
                    {device.client_name} · last used {ago(device.last_used_at)}
                  </.meta>
                </div>
                <.button
                  variant="ghost"
                  size="sm"
                  phx-click="sign_out_device"
                  phx-value-device={device.id}
                >
                  Sign out
                </.button>
              </li>
            </ul>
          </div>
        </.admin_card>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    {:ok,
     socket
     |> assign(page_title: "Users", add_form: nil, panel: nil, devices: [])
     |> load()}
  end

  defp load(socket), do: assign(socket, :users, Users.list_users(socket.assigns.current_scope))

  @impl true
  def handle_event("show_add", _params, socket) do
    {:noreply, assign(socket, :add_form, to_form(%{"role" => "user"}, as: :user))}
  end

  def handle_event("hide_add", _params, socket), do: {:noreply, assign(socket, :add_form, nil)}

  def handle_event("create", %{"user" => attrs}, socket) do
    case Users.create_user(socket.assigns.current_scope, attrs) do
      {:ok, _user} -> {:noreply, socket |> assign(:add_form, nil) |> load()}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("toggle_panel", %{"id" => id, "panel" => panel}, socket) do
    id = String.to_integer(id)
    panel = if panel == "devices", do: :devices, else: :password

    if socket.assigns.panel == {id, panel} do
      {:noreply, assign(socket, :panel, nil)}
    else
      devices =
        if panel == :devices, do: Users.list_devices(socket.assigns.current_scope, id), else: []

      {:noreply, assign(socket, panel: {id, panel}, devices: devices)}
    end
  end

  def handle_event("set_role", %{"user_id" => id, "user" => %{"role" => role}}, socket) do
    update(socket, id, %{"role" => role}, "Role changed.")
  end

  def handle_event("update", %{"id" => id, "disabled" => disabled}, socket) do
    update(socket, id, %{"disabled" => disabled == "true"}, "Saved.")
  end

  def handle_event(
        "set_password",
        %{"user_id" => id, "password" => %{"password" => password}},
        socket
      ) do
    socket
    |> assign(:panel, nil)
    |> update(id, %{"password" => password}, "Password set. They're signed out everywhere.")
  end

  def handle_event("sign_out_everywhere", %{"id" => id}, socket) do
    socket.assigns.current_scope
    |> Users.sign_out_everywhere(String.to_integer(id))
    |> reply(socket, "Signed out everywhere.")
  end

  def handle_event("sign_out_device", %{"device" => device_id}, socket) do
    socket.assigns.current_scope
    |> Users.sign_out_device(device_id)
    |> reply(assign(socket, :panel, nil), "Signed out.")
  end

  def handle_event("delete", %{"id" => id}, socket) do
    socket.assigns.current_scope
    |> Users.delete_user(String.to_integer(id))
    |> reply(socket, "Deleted.")
  end

  defp update(socket, id, attrs, message) do
    socket.assigns.current_scope
    |> Users.update_user(String.to_integer(id), attrs)
    |> reply(socket, message)
  end

  defp reply({:error, reason}, socket, _message),
    do: {:noreply, put_flash(socket, :error, error_message(reason))}

  defp reply(_ok, socket, message), do: {:noreply, socket |> put_flash(:info, message) |> load()}
end

defmodule ThaliaWeb.AdminLive.Apps do
  @moduledoc """
  The OAuth applications that may sign people in. A confidential app's
  secret is shown once, right after registering it.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Apps

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="apps" title="Apps">
        <:actions>
          <.button :if={!@add_form} id="register-app" variant="primary" phx-click="show_add">
            Register app
          </.button>
        </:actions>

        <.admin_card :if={@secret} id="client-secret" highlight>
          <h3 class="font-semibold">Secret for {@secret.client_id}</h3>
          <.meta>Copy it now: it won't be shown again.</.meta>
          <code class="mt-3 block break-all border border-line bg-bg p-3 font-mono text-sm">
            {@secret.secret}
          </code>
          <.button variant="primary" class="mt-3" phx-click="dismiss_secret">I've saved it</.button>
        </.admin_card>

        <.admin_card :if={@add_form} id="register-app-card">
          <h3 class="mb-4 font-semibold">Register an app</h3>
          <.form for={@add_form} id="register-app-form" phx-submit="create">
            <div class="grid gap-x-4 sm:grid-cols-3">
              <.input
                field={@add_form[:client_id]}
                label="Client id"
                pattern="[A-Za-z0-9._\-]{1,64}"
                required
              />
              <.input field={@add_form[:name]} label="Name" placeholder="Shown on the sign-in page" />
              <.input
                field={@add_form[:type]}
                type="select"
                label="Type"
                options={[
                  {"Public (browser or native app)", "public"},
                  {"Confidential (server, gets a secret)", "confidential"}
                ]}
              />
            </div>
            <.input
              field={@add_form[:redirect_uris]}
              type="textarea"
              label="Redirect URIs"
              rows="3"
              placeholder="https://app.example.com/auth/callback"
              spellcheck="false"
            />
            <.meta class="-mt-2 mb-4 text-xs">
              One per line. https, http to localhost only, or an app's own scheme.
            </.meta>
            <fieldset class="mb-4">
              <legend class="mb-1 text-xs font-semibold uppercase tracking-wide text-muted">
                Grants
              </legend>
              <label :for={{value, label} <- Apps.grants()} class="flex items-center gap-2 text-sm">
                <input
                  type="checkbox"
                  name="client[grant_types][]"
                  value={value}
                  checked={value != "urn:ietf:params:oauth:grant-type:device_code"}
                  class="size-4 accent-accent"
                />
                {label}
              </label>
            </fieldset>
            <fieldset class="mb-4">
              <legend class="mb-1 text-xs font-semibold uppercase tracking-wide text-muted">
                Scopes it may be granted
              </legend>
              <div class="grid grid-cols-2 sm:grid-cols-3">
                <label :for={scope <- Apps.scopes()} class="flex items-center gap-2 text-sm">
                  <input
                    type="checkbox"
                    name="client[scopes][]"
                    value={scope}
                    checked={scope not in ["admin", "library:manage"]}
                    class="size-4 accent-accent"
                  />
                  <code>{scope}</code>
                </label>
              </div>
              <.meta class="text-xs">People still only get what their role allows.</.meta>
            </fieldset>
            <div class="flex gap-2">
              <.button variant="primary" phx-disable-with="Registering…">Register</.button>
              <.button type="button" variant="ghost" phx-click="hide_add">Cancel</.button>
            </div>
          </.form>
        </.admin_card>

        <.empty :if={@clients == []} id="no-apps">No apps registered.</.empty>

        <.admin_card :for={client <- @clients} id={"app-#{client.client_id}"}>
          <header class="flex flex-wrap items-start justify-between gap-3">
            <div>
              <h3 class="flex flex-wrap items-center gap-2 font-semibold">
                {client.name}
                <.tag>{client.type}</.tag>
                <.tag :if={client.built_in} variant="accent">built in</.tag>
              </h3>
              <.meta><code>{client.client_id}</code> · added {ago(client.created_at)}</.meta>
            </div>
            <.button
              :if={!client.built_in}
              variant="danger"
              size="sm"
              phx-click="delete"
              phx-value-id={client.client_id}
              data-confirm={"Remove #{client.client_id}? Everyone using it is signed out."}
            >
              Remove
            </.button>
          </header>
          <dl class="mt-4 grid grid-cols-[6rem_1fr] gap-y-2 text-sm">
            <dt class="text-muted">Scopes</dt>
            <dd class="flex flex-wrap gap-1">
              <.tag :for={s <- client.scopes}>{s}</.tag>
            </dd>
            <dt class="text-muted">Grants</dt>
            <dd class="flex flex-wrap gap-1">
              <.tag :for={g <- client.grant_types}>{grant_label(g)}</.tag>
            </dd>
            <dt :if={client.redirect_uris != []} class="text-muted">Redirects</dt>
            <dd :if={client.redirect_uris != []}>
              <code :for={uri <- client.redirect_uris} class="block text-xs">{uri}</code>
            </dd>
          </dl>
        </.admin_card>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    {:ok, socket |> assign(page_title: "Apps", add_form: nil, secret: nil) |> load()}
  end

  defp load(socket), do: assign(socket, :clients, Apps.list_clients(socket.assigns.current_scope))

  @impl true
  def handle_event("show_add", _params, socket) do
    {:noreply, assign(socket, :add_form, to_form(%{"type" => "public"}, as: :client))}
  end

  def handle_event("hide_add", _params, socket), do: {:noreply, assign(socket, :add_form, nil)}

  def handle_event("dismiss_secret", _params, socket),
    do: {:noreply, assign(socket, :secret, nil)}

  def handle_event("create", %{"client" => params}, socket) do
    attrs =
      params
      |> Map.update("redirect_uris", [], &String.split(&1, ~r/\s+/, trim: true))
      |> Map.put_new("grant_types", [])
      |> Map.put_new("scopes", [])

    case Apps.create_client(socket.assigns.current_scope, attrs) do
      {:ok, client, secret} ->
        secret = secret && %{client_id: client.client_id, secret: secret}
        {:noreply, socket |> assign(add_form: nil, secret: secret) |> load()}

      {:error, reason} ->
        {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("delete", %{"id" => client_id}, socket) do
    case Apps.delete_client(socket.assigns.current_scope, client_id) do
      :ok -> {:noreply, load(socket)}
      {:error, reason} -> {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  defp grant_label("urn:ietf:params:oauth:grant-type:device_code"), do: "device code"
  defp grant_label(grant), do: String.replace(grant, "_", " ")
end

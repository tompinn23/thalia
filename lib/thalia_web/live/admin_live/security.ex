defmodule ThaliaWeb.AdminLive.Security do
  @moduledoc """
  Security policy settings, signing keys, and the audit log. The audit log
  can grow long, so it's a stream: filtering resets it with the matching
  events, and "Load more" appends the next page.
  """
  use ThaliaWeb, :live_view

  alias Thalia.{Security, Server}
  alias Thalia.Security.Key
  alias ThaliaWeb.AdminLive.SettingsForm

  @groups [:security]
  @audit_page 50

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="policy" title="Policy">
        <.settings_form id="security-settings" settings={@settings} />
      </.admin_section>

      <.admin_section id="keys" title="Signing keys">
        <:actions>
          <.button
            id="rotate-keys"
            variant="ghost"
            phx-click="rotate"
            data-confirm="Rotate keys? The new key signs in a few minutes; nobody is signed out."
          >
            Rotate
          </.button>

          <.button
            id="rotate-keys-now"
            variant="danger"
            phx-click="rotate"
            phx-value-immediate="true"
            data-confirm="Sign everyone out, you included?"
          >
            Rotate now, revoke all
          </.button>
        </:actions>

        <.empty :if={@keys == []} id="no-keys">No keys yet.</.empty>

        <div :if={@keys != []} class="overflow-x-auto border border-line bg-surface">
          <.table id="key-table" rows={@keys}>
            <:col :let={key} label="Key"><code>{String.slice(key.kid, 0, 16)}</code></:col>

            <:col :let={key} label="Used for">
              {if key.use == :access_token, do: "Access tokens", else: "Media URLs"}
            </:col>

            <:col :let={key} label="State">
              <% state = Key.state(key) %>
              <.tag variant={if state == :pending, do: "accent", else: "plain"}>{state}</.tag>
            </:col>

            <:col :let={key} label="Published">{ago(key.created_at)}</:col>

            <:col :let={key} label="Signs from">{ago(key.activates_at)}</:col>

            <:col :let={key} label="Retires">{ago(key.retired_at)}</:col>
          </.table>
        </div>
      </.admin_section>

      <.admin_section id="audit" title="Audit log">
        <:actions>
          <.form for={@filter} id="audit-filter" phx-change="filter">
            <.input field={@filter[:problems]} type="checkbox" label="Problems only" />
          </.form>
        </:actions>

        <div class="overflow-x-auto border border-line bg-surface">
          <table class="w-full text-left text-sm">
            <thead class="text-xs uppercase tracking-wide text-muted">
              <tr>
                <th class="px-3 py-2">When</th>

                <th class="px-3 py-2">Event</th>

                <th class="px-3 py-2">Account</th>

                <th class="px-3 py-2">IP</th>

                <th class="px-3 py-2">Detail</th>
              </tr>
            </thead>

            <tbody id="audit-events" phx-update="stream">
              <tr id="audit-empty" class="hidden only:table-row">
                <td colspan="5" class="px-3 py-6 text-center text-muted">Nothing to show.</td>
              </tr>

              <tr
                :for={{dom_id, e} <- @streams.events}
                id={dom_id}
                class={["border-t border-line", Security.alarming?(e.type) && "text-danger"]}
              >
                <td class="px-3 py-2">{ago(e.at)}</td>

                <td class="px-3 py-2">{String.replace(e.type, "_", " ")}</td>

                <td class="px-3 py-2">
                  {e.username || (e.user_id && "##{e.user_id}") || "–"}
                  <span :if={e.actor_id && e.actor_id != e.user_id} class="text-muted">
                    by #{e.actor_id}
                  </span>
                </td>

                <td class="px-3 py-2"><code>{e.ip || "–"}</code></td>

                <td class="px-3 py-2 text-muted">{e.detail}</td>
              </tr>
            </tbody>
          </table>
        </div>

        <.button :if={@loaded < @total} id="audit-more" variant="ghost" phx-click="more">
          Load more ({@total - @loaded} older)
        </.button>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    scope = socket.assigns.current_scope

    {:ok,
     socket
     |> assign(:page_title, "Security")
     |> assign(:settings, Server.list_settings(scope, @groups))
     |> assign(:keys, Security.list_keys(scope))
     |> assign(:problems_only?, false)
     |> assign(:filter, to_form(%{"problems" => "false"}, as: :filter))
     |> load_audit(reset: true)}
  end

  @impl true
  def handle_event("save_settings", %{"settings" => params}, socket) do
    {:noreply, SettingsForm.save(socket, params, @groups)}
  end

  def handle_event("rotate", params, socket) do
    immediate? = params["immediate"] == "true"

    case Security.rotate_keys(socket.assigns.current_scope, immediate: immediate?) do
      {:ok, _kid} ->
        {:noreply, assign(socket, :keys, Security.list_keys(socket.assigns.current_scope))}

      {:error, reason} ->
        {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end

  def handle_event("filter", %{"filter" => %{"problems" => problems}}, socket) do
    {:noreply,
     socket
     |> assign(:problems_only?, problems == "true")
     |> assign(:filter, to_form(%{"problems" => problems}, as: :filter))
     |> load_audit(reset: true)}
  end

  def handle_event("more", _params, socket), do: {:noreply, load_audit(socket, reset: false)}

  # Loads a page of events (the first, or the next) into the stream.
  # Filtering happens here for now; with a real backend, pass the filter to
  # list_audit_events/2 so the database does it.
  defp load_audit(socket, reset: reset?) do
    offset = if reset?, do: 0, else: socket.assigns.loaded

    page =
      Security.list_audit_events(socket.assigns.current_scope, offset: offset, limit: @audit_page)

    shown =
      if socket.assigns.problems_only?,
        do: Enum.filter(page.items, &Security.alarming?(&1.type)),
        else: page.items

    socket
    |> assign(:loaded, offset + length(page.items))
    |> assign(:total, page.total)
    |> stream(:events, shown, reset: reset?)
  end
end

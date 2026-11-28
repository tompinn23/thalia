defmodule ThaliaWeb.AdminLive.Server do
  @moduledoc "The server's address, its settings, and addresses it could be reached on."
  use ThaliaWeb, :live_view

  alias Thalia.Server
  alias ThaliaWeb.AdminLive.SettingsForm

  @groups [:server]

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="server" title="Server">
        <.admin_card id="server-info">
          <h3 class="font-semibold">Primary address</h3>

          <p class="mt-1 font-mono text-sm">{@info.url || "Not set"}</p>

          <.meta class="mt-1">Apps sign in through this address. {@info.name} {@info.version}</.meta>
        </.admin_card>
        <.settings_form id="server-settings" settings={@settings} />
        <.admin_card :if={@addresses != []} id="detected-addresses">
          <h3 class="font-semibold">Addresses this machine has</h3>

          <.meta>Add the ones your apps can reach.</.meta>

          <ul class="mt-3 divide-y divide-line border border-line">
            <li :for={address <- @addresses} class="flex items-center justify-between px-3 py-2">
              <div>
                <code class="text-sm">{address.url}</code>
                <span class="ml-2 text-xs text-muted">{address.interface_name}</span>
              </div>

              <.button variant="ghost" size="sm" phx-click="add_address" phx-value-url={address.url}>
                Add
              </.button>
            </li>
          </ul>
        </.admin_card>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    scope = socket.assigns.current_scope

    {:ok,
     socket
     |> assign(:page_title, "Server")
     |> assign(:info, Server.system_info(scope))
     |> assign(:settings, Server.list_settings(scope, @groups))
     |> assign(:addresses, Server.detected_addresses(scope))}
  end

  @impl true
  def handle_event("save_settings", %{"settings" => params}, socket) do
    {:noreply, SettingsForm.save(socket, params, @groups)}
  end

  # The addresses apps may use are one comma-separated setting.
  def handle_event("add_address", %{"url" => url}, socket) do
    scope = socket.assigns.current_scope
    current = Enum.find(socket.assigns.settings, &(&1.key == "server.endpoints"))
    existing = String.split((current && current.value) || "", ",", trim: true)

    case Server.save_setting(scope, "server.endpoints", Enum.join(existing ++ [url], ",")) do
      {:ok, _setting} ->
        {:noreply, assign(socket, :settings, Server.list_settings(scope, @groups))}

      {:error, reason} ->
        {:noreply, put_flash(socket, :error, error_message(reason))}
    end
  end
end

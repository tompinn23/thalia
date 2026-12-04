defmodule ThaliaWeb.AdminLive.Server do
  @moduledoc """
  The server's settings, and the addresses apps may reach it at (`Thalia.Server.endpoints/0`):
  automatic until an admin adds or removes one, then the `server.endpoints` setting.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Server
  alias ThaliaWeb.AdminLive.SettingsForm

  @groups [:server]
  @endpoints_key "server.endpoints"

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="server" title="Server">
        <.admin_card id="server-info">
          <h3 class="font-semibold">{@info.name}</h3>

          <.meta class="mt-1">{@info.version}</.meta>
        </.admin_card>
        <.admin_card id="endpoints">
          <div class="flex flex-wrap items-baseline justify-between gap-3">
            <h3 class="font-semibold">Addresses apps can use</h3>

            <div class="flex gap-2">
              <.button
                :if={@endpoints_saved?}
                id="reset-endpoints"
                variant="ghost"
                size="sm"
                phx-click="reset_endpoints"
              >
                Back to automatic
              </.button>
              <.button
                id="detect-addresses"
                variant="ghost"
                size="sm"
                phx-click="detect_addresses"
                phx-disable-with="Detecting…"
              >
                Detect addresses
              </.button>
            </div>
          </div>

          <ul class="mt-3 divide-y divide-line border border-line">
            <li
              :for={url <- @endpoints}
              id={"endpoint-#{dom_key(url)}"}
              class="flex items-center justify-between px-3 py-2"
            >
              <code class="text-sm">{url}</code>
              <.button
                :if={length(@endpoints) > 1}
                id={"remove-endpoint-#{dom_key(url)}"}
                variant="ghost"
                size="sm"
                phx-click="remove_endpoint"
                phx-value-url={url}
              >
                Remove
              </.button>
            </li>
          </ul>

          <.form
            for={@endpoint_form}
            id="add-endpoint-form"
            phx-submit="add_endpoint"
            class="mt-4 flex items-end gap-2"
          >
            <div class="grow">
              <.input
                field={@endpoint_form[:url]}
                type="text"
                label="Add an address"
                placeholder="https://media.example.com"
              />
            </div>
            <.button id="add-endpoint" class="mb-2">Add</.button>
          </.form>
        </.admin_card>
        <.admin_card :if={@suggestions} id="detected-addresses">
          <h3 class="font-semibold">Addresses found</h3>

          <.meta :if={@suggestions == []} class="mt-1">
            Every address found is listed already.
          </.meta>

          <ul :if={@suggestions != []} class="mt-3 divide-y divide-line border border-line">
            <li
              :for={address <- @suggestions}
              id={"detected-#{dom_key(address.url)}"}
              class="flex items-center justify-between px-3 py-2"
            >
              <div>
                <code class="text-sm">{address.url}</code>
                <span class="ml-2 text-xs text-muted">{address.interface_name}</span>
              </div>

              <.button
                id={"add-detected-#{dom_key(address.url)}"}
                variant="ghost"
                size="sm"
                phx-click="add_endpoint"
                phx-value-url={address.url}
              >
                Add
              </.button>
            </li>
          </ul>
        </.admin_card>
        <.settings_form
          id="server-settings"
          settings={Enum.reject(@settings, &(&1.key == @endpoints_key))}
        />
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    {:ok,
     socket
     |> assign(:page_title, "Server")
     |> assign(:endpoints_key, @endpoints_key)
     |> assign(:suggestions, nil)
     |> assign(:endpoint_form, to_form(%{"url" => ""}, as: :endpoint))
     |> load()}
  end

  @impl true
  def handle_event("save_settings", %{"settings" => params}, socket) do
    {:noreply, socket |> SettingsForm.save(params, @groups) |> load()}
  end

  def handle_event("detect_addresses", _params, socket) do
    suggestions = Server.detected_addresses(socket.assigns.current_scope)
    {:noreply, socket |> assign(:suggestions, suggestions) |> load()}
  end

  def handle_event("add_endpoint", %{"endpoint" => %{"url" => url}}, socket) do
    {:noreply, save_endpoints(socket, socket.assigns.endpoints ++ [url])}
  end

  def handle_event("add_endpoint", %{"url" => url}, socket) do
    {:noreply, save_endpoints(socket, socket.assigns.endpoints ++ [url])}
  end

  def handle_event("remove_endpoint", %{"url" => url}, socket) do
    {:noreply, save_endpoints(socket, socket.assigns.endpoints -- [url])}
  end

  def handle_event("reset_endpoints", _params, socket) do
    {:noreply, save_endpoints(socket, nil)}
  end

  # The first change keeps the automatic list as it is now, with the change made.
  defp save_endpoints(socket, urls) do
    value = urls && Enum.join(urls, ",")

    case Server.save_setting(socket.assigns.current_scope, @endpoints_key, value) do
      {:ok, _setting} ->
        socket
        |> assign(:endpoint_form, to_form(%{"url" => ""}, as: :endpoint))
        |> load()

      {:error, reason} ->
        put_flash(socket, :error, error_message(reason))
    end
  end

  defp load(socket) do
    settings = Server.list_settings(socket.assigns.current_scope, @groups)
    endpoints = Server.endpoints()

    socket
    |> assign(:info, Server.system_info())
    |> assign(:settings, settings)
    |> assign(:endpoints, endpoints)
    |> assign(:endpoints_saved?, Enum.find(settings, &(&1.key == @endpoints_key)).value != nil)
    |> assign(
      :suggestions,
      socket.assigns.suggestions &&
        Enum.reject(socket.assigns.suggestions, &(&1.url in endpoints))
    )
  end

  defp dom_key(url), do: String.replace(url, ~r/[^A-Za-z0-9]+/, "-")
end

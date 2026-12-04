defmodule ThaliaWeb.AdminLive.Logs do
  @moduledoc """
  The server's log (`Thalia.Logs`), newest first, at a chosen level or above. Reloads every few
  seconds while open.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Logs

  @refresh_ms 3000
  @shown 500
  @levels ~w(info warning error)

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="logs" title="Logs">
        <:actions>
          <.form for={@filter} id="log-filter" phx-change="filter">
            <.input
              field={@filter[:level]}
              type="select"
              options={[
                {"Info and above", "info"},
                {"Warnings and errors", "warning"},
                {"Errors", "error"}
              ]}
            />
          </.form>
        </:actions>

        <div class="overflow-x-auto border border-line bg-surface">
          <ol id="log-events" phx-update="stream" class="divide-y divide-line font-mono text-xs">
            <li id="log-events-empty" class="hidden px-4 py-8 text-center text-muted only:block">
              Nothing logged.
            </li>
            <li
              :for={{id, event} <- @streams.events}
              id={id}
              class="grid grid-cols-[auto_auto_1fr] gap-3 px-4 py-1.5"
            >
              <time class="whitespace-nowrap text-muted">
                {Calendar.strftime(event.at, "%Y-%m-%d %H:%M:%S")}
              </time>
              <span class={[
                "w-16",
                event.level == :warning && "text-accent",
                event.level in [:error, :critical, :alert, :emergency] && "text-danger"
              ]}>
                {event.level}
              </span>
              <span class="whitespace-pre-wrap break-all">{event.message}</span>
            </li>
          </ol>
        </div>
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    if connected?(socket), do: :timer.send_interval(@refresh_ms, :refresh)

    {:ok,
     socket
     |> assign(:page_title, "Logs")
     |> assign(:filter, to_form(%{"level" => "info"}, as: :filter))
     |> load()}
  end

  @impl true
  def handle_info(:refresh, socket), do: {:noreply, load(socket)}

  @impl true
  def handle_event("filter", %{"filter" => %{"level" => level}}, socket) when level in @levels do
    {:noreply, socket |> assign(:filter, to_form(%{"level" => level}, as: :filter)) |> load()}
  end

  defp load(socket) do
    level = String.to_existing_atom(socket.assigns.filter[:level].value)

    events =
      level
      |> Logs.recent(@shown)
      |> Enum.with_index(fn event, i -> Map.put(event, :id, i) end)

    stream(socket, :events, events, reset: true)
  end
end

defmodule ThaliaWeb.AdminLive.Playback do
  @moduledoc """
  Who is playing what (refreshed every few seconds), what the hardware can
  do, and the transcoding and thumbnail settings.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Server
  alias ThaliaWeb.AdminLive.SettingsForm

  @groups [:playback, :thumbnails]
  @refresh_ms 5000

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Admin" />
      <.admin_section id="now-playing" title="Now playing">
        <.empty :if={@playing == []} id="nothing-playing">Nobody is watching anything.</.empty>

        <.admin_card :for={p <- @playing} id={"playing-#{p.id}"}>
          <div class="flex flex-wrap items-baseline justify-between gap-2">
            <h3 class="font-semibold">
              {if p.show_title, do: "#{p.show_title} · #{p.item.title}", else: p.item.title}
            </h3>

            <.tag variant={if p.method == :transcode, do: "accent", else: "plain"}>{p.method}</.tag>
          </div>

          <.meta>{p.username || "##{p.user_id}"} · {p.device || "Unknown device"} · {p.state}</.meta>

          <.meta :if={p.reasons != []} class="text-xs">{Enum.join(p.reasons, "; ")}</.meta>

          <.progress_bar
            :if={p.position_ms && p.item.duration_ms}
            value={min(p.position_ms / p.item.duration_ms, 1.0)}
            class="mt-3"
          />
        </.admin_card>
      </.admin_section>

      <.admin_section id="hardware" title="Hardware">
        <.empty :if={!@hardware} id="no-hardware">Not checked yet.</.empty>

        <.admin_card :if={@hardware} id="hardware-report">
          <.meta>
            ffmpeg {@hardware.ffmpeg_version} · hardware {if @hardware.hardware_enabled,
              do: "on",
              else: "off"} · playing now: {@hardware.load.transcodes} transcoded, {@hardware.load.remuxes} remuxed, {@hardware.load.direct_plays} direct
          </.meta>

          <ul class="mt-3 flex flex-wrap gap-2">
            <li :for={e <- @hardware.encoders}>
              <.tag variant={if e.hardware, do: "accent", else: "plain"}>
                {e.codec} · {e.encoder}
              </.tag>
            </li>
          </ul>

          <ul :if={@hardware.notes != []} class="mt-3 list-disc pl-5 text-sm text-muted">
            <li :for={note <- @hardware.notes}>{note}</li>
          </ul>
        </.admin_card>
      </.admin_section>

      <.admin_section id="playback-settings" title="Transcoding and thumbnails">
        <.settings_form id="playback-settings-form" settings={@settings} />
      </.admin_section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    scope = socket.assigns.current_scope
    if connected?(socket), do: :timer.send_interval(@refresh_ms, :refresh)

    {:ok,
     socket
     |> assign(:page_title, "Playback")
     |> assign(:playing, Server.now_playing(scope))
     |> assign(:hardware, Server.hardware_report(scope))
     |> assign(:settings, Server.list_settings(scope, @groups))}
  end

  @impl true
  def handle_info(:refresh, socket) do
    {:noreply, assign(socket, :playing, Server.now_playing(socket.assigns.current_scope))}
  end

  @impl true
  def handle_event("save_settings", %{"settings" => params}, socket) do
    {:noreply, SettingsForm.save(socket, params, @groups)}
  end
end

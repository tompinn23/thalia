defmodule ThaliaWeb.WatchLive do
  @moduledoc """
  The player page.

  The `Player` hook (assets/js/hooks/player.js) owns the `<video>`. When it
  mounts it sends `"start"` with a `Thalia.Media.PlaybackRequest` (what the
  browser can play, as the API's `Device`); the server asks
  `Thalia.Media.start_playback/3` how to play the item and replies with a URL.
  While playing, the hook sends `"progress"` every few seconds, and `"ended"`
  at the end, which moves on to the next episode.

  The video sits in a `phx-update="ignore"` container so LiveView never
  touches it after the first render; messages render outside it.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Media
  alias Thalia.Media.{Playback, PlaybackRequest, SubtitleTrack}

  require Logger

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice :if={!@info} id="nothing-to-play" title="Nothing to play here" />
      <section :if={@info} class="px-[clamp(16px,4vw,48px)]">
        <div class="relative aspect-video w-full overflow-hidden bg-black">
          <div
            id="player"
            phx-hook="Player"
            phx-update="ignore"
            data-start-ms={(@info.item.watch && @info.item.watch.position_ms) || 0}
            class="size-full"
          >
            <video class="size-full" controls playsinline preload="metadata"></video>
          </div>

          <div
            :if={@error}
            id="player-error"
            class="absolute inset-0 grid place-items-center bg-bg/85 p-6 text-center"
          >
            <div>
              <p class="font-display text-xl">Can't play this here</p>

              <p class="mt-2 text-sm text-muted">{@error}</p>
            </div>
          </div>
        </div>

        <header class="mt-5 flex flex-wrap items-start justify-between gap-4">
          <div>
            <p :if={@info.show} class="text-sm text-muted">
              <.link navigate={~p"/shows/#{@info.show.id}"} class="hover:text-accent">
                {@info.show.title}
              </.link>
              <span :if={episode_label(@info.item) != ""}> · {episode_label(@info.item)}</span>
            </p>

            <h1 class="font-display text-2xl">{@info.item.title}</h1>

            <p :if={@info.item.overview} class="mt-2 max-w-3xl text-sm text-ink/80">
              {@info.item.overview}
            </p>
          </div>

          <.button :if={@next} id="next-episode" variant="ghost" navigate={~p"/watch/#{@next.id}"}>
            Next: {episode_label(@next)} <.icon name="hero-arrow-right" class="size-4" />
          </.button>
        </header>
      </section>
    </Layouts.app>
    """
  end

  @impl true
  def mount(%{"id" => id}, _session, socket) do
    scope = socket.assigns.current_scope
    info = (id = parse_id(id)) && Media.get_watch_info(scope, id)
    info = if info && info.item.type in [:movie, :episode], do: info

    {:ok,
     socket
     |> assign(info: info, error: nil)
     |> assign(:next, info && Media.next_episode(scope, info.item))
     |> assign(:page_title, page_title(info))}
  end

  @impl true
  # The hook sends %{"device" => %{...}, "start_ms" => 0}: a PlaybackRequest's
  # fields, snake_case. Casting it validates the device before the backend sees it.
  def handle_event("start", params, socket) do
    %{current_scope: scope, info: info} = socket.assigns

    with {:ok, request} <- PlaybackRequest.new(params),
         {:ok, %Playback{method: method} = playback} when method != :unplayable <-
           Media.start_playback(scope, info.item.id, request) do
      reply = %{
        method: method,
        url: playback.url,
        start_ms: request.start_ms || 0,
        subtitle_url: browser_subtitle_url(playback.subtitle)
      }

      {:reply, reply, socket}
    else
      {:ok, %Playback{reasons: reasons}} ->
        {:reply, %{}, assign(socket, :error, Enum.join(reasons, " "))}

      {:error, %Ecto.Changeset{}} ->
        {:reply, %{},
         assign(socket, :error, "This browser sent a playback request the server can't read.")}

      {:error, reason} ->
        {:reply, %{}, assign(socket, :error, error_message(reason))}
    end
  end

  # A failed progress report is logged, not shown: it shouldn't interrupt playback.
  def handle_event("progress", %{"position_ms" => position}, socket) when is_number(position) do
    %{current_scope: scope, info: info} = socket.assigns
    position_ms = max(trunc(position), 0)

    case Media.report_progress(scope, info.item.id, position_ms) do
      {:ok, _item} ->
        :ok

      {:error, reason} ->
        Logger.warning(
          "Progress report failed for item #{info.item.id} at #{position_ms} ms: #{inspect(reason)}"
        )
    end

    {:noreply, socket}
  end

  def handle_event("ended", _params, socket) do
    case socket.assigns.next do
      nil -> {:noreply, socket}
      next -> {:noreply, push_navigate(socket, to: ~p"/watch/#{next.id}")}
    end
  end

  # A <track> element only plays WebVTT; other deliveries (burned in, or a
  # format the browser didn't ask for) have nothing to load beside the video.
  defp browser_subtitle_url(%SubtitleTrack{delivery: d, format: :vtt, url: url})
       when d in [:external, :convert],
       do: url

  defp browser_subtitle_url(_subtitle), do: nil

  defp page_title(nil), do: "Nothing to play"
  defp page_title(%{show: nil, item: item}), do: item.title
  defp page_title(%{show: show, item: item}), do: "#{show.title} · #{item.title}"
end

defmodule ThaliaWeb.WatchLive do
  @moduledoc """
  The player page.

  The `Player` hook (assets/js/hooks/player.js) owns the `<video>`. When it
  mounts it reports what the browser can play (`"start"`); the server asks
  `Thalia.Media.start_playback/3` how to play the item and replies with a URL.
  While playing, the hook sends `"progress"` every few seconds, and `"ended"`
  at the end, which moves on to the next episode.

  The video sits in a `phx-update="ignore"` container so LiveView never
  touches it after the first render; messages render outside it.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Media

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
  def handle_event("start", %{"device" => device}, socket) do
    %{current_scope: scope, info: info} = socket.assigns

    case Media.start_playback(scope, info.item.id, device) do
      {:ok, %{method: :unplayable} = playback} ->
        {:reply, %{}, assign(socket, :error, Enum.join(playback.reasons, " "))}

      {:ok, playback} ->
        {:reply, Map.take(playback, [:method, :url, :start_ms, :subtitle_url]), socket}

      {:error, reason} ->
        {:reply, %{}, assign(socket, :error, error_message(reason))}
    end
  end

  def handle_event("progress", %{"position_ms" => position, "state" => state}, socket)
      when state in ["playing", "paused", "stopped"] do
    %{current_scope: scope, info: info} = socket.assigns

    :ok =
      Media.report_progress(scope, info.item.id, trunc(position), String.to_existing_atom(state))

    {:noreply, socket}
  end

  def handle_event("ended", _params, socket) do
    case socket.assigns.next do
      nil -> {:noreply, socket}
      next -> {:noreply, push_navigate(socket, to: ~p"/watch/#{next.id}")}
    end
  end

  defp page_title(nil), do: "Nothing to play"
  defp page_title(%{show: nil, item: item}), do: item.title
  defp page_title(%{show: show, item: item}), do: "#{show.title} · #{item.title}"
end

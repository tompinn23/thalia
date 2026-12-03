defmodule ThaliaWeb.WatchLive do
  @moduledoc """
  The player page.

  The `Player` hook (assets/js/hooks/player.js) builds the player (assets/js/player) in a
  `phx-update="ignore"` container, from the item described in its data attributes, and plays
  it over the JSON API as the signed-in browser: playback, progress, segments and trickplay
  all go through `/api/v1`. The one message back is `"next"`, which moves on to the next
  episode when the up-next countdown ends.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Media

  @poster_width 1920
  @next_art_width 320

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice :if={!@info} id="nothing-to-play" title="Nothing to play here" />
      <div
        :if={@info}
        id="player"
        phx-hook="Player"
        phx-update="ignore"
        class="player"
        data-item-id={@info.item.id}
        data-start-ms={(@info.item.watch && @info.item.watch.position_ms) || 0}
        data-duration-ms={@info.item.duration_ms}
        data-title={title(@info)}
        data-subtitle={subtitle(@info)}
        data-poster={poster(@info)}
        data-back={back_path(@info)}
        data-next-label={@next && next_label(@next)}
        data-next-art={@next && next_art(@next, @info.show)}
      >
      </div>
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
     |> assign(:info, info)
     |> assign(:next, info && Media.next_episode(scope, info.item))
     |> assign(:page_title, page_title(info))}
  end

  @impl true
  def handle_event("next", _params, socket) do
    case socket.assigns.next do
      nil -> {:noreply, socket}
      next -> {:noreply, push_navigate(socket, to: ~p"/watch/#{next.id}")}
    end
  end

  # An episode is titled by its show, a movie by itself.
  defp title(%{show: nil, item: item}), do: item.title
  defp title(%{show: show}), do: show.title

  defp subtitle(%{show: nil, item: item}), do: item.year && to_string(item.year)

  defp subtitle(%{item: item}),
    do: [episode_label(item), item.title] |> Enum.reject(&(&1 in [nil, ""])) |> Enum.join(" · ")

  defp poster(%{item: item, show: show}) do
    image_url(item, :backdrop, @poster_width) || image_url(show, :backdrop, @poster_width) ||
      image_url(item, :thumb, @poster_width)
  end

  defp back_path(%{show: nil, item: item}), do: item_path(item)
  defp back_path(%{show: show}), do: item_path(show)

  defp next_label(next),
    do: [episode_label(next), next.title] |> Enum.reject(&(&1 in [nil, ""])) |> Enum.join(" · ")

  defp next_art(next, show),
    do: image_url(next, :thumb, @next_art_width) || image_url(show, :backdrop, @next_art_width)

  defp page_title(nil), do: "Nothing to play"
  defp page_title(%{show: nil, item: item}), do: item.title
  defp page_title(%{show: show, item: item}), do: "#{show.title} · #{item.title}"
end

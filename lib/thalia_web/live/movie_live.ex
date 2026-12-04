defmodule ThaliaWeb.MovieLive do
  @moduledoc "A movie: its details, a Play button, what its files are, and its cast and crew."
  use ThaliaWeb, :live_view

  on_mount ThaliaWeb.ItemActions

  alias Thalia.Media
  alias ThaliaWeb.ItemActions

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice :if={!@info} id="no-movie" title="No such movie" />

      <.item_hero :if={@info} item={@info.item} id="movie-hero">
        <:meta>
          <span>{item_subtitle(@info.item)}</span>
          <span :if={time_left(@info.item)}>{time_left(@info.item)}</span>
        </:meta>
        <.progress_bar
          :if={progress(@info.item)}
          value={progress(@info.item)}
          class="mt-5 max-w-sm"
        />
        <:actions>
          <.button id="play" variant="primary" navigate={~p"/watch/#{@info.item.id}"}>
            <.icon name="hero-play-solid" class="size-4" />{play_label(@info.item)}
          </.button>
          <.item_menu
            id="movie-menu"
            size="large"
            label={"More actions for #{@info.item.title}"}
            actions={ItemActions.menu(assigns, @info.item)}
          />
        </:actions>
      </.item_hero>

      <ul
        :for={file <- (@info && @info.files) || []}
        class="flex flex-wrap gap-2 px-[clamp(16px,4vw,48px)] pb-2"
        aria-label="File details"
      >
        <li :for={badge <- file_badges(file)}>
          <.tag>{badge}</.tag>
        </li>
      </ul>

      <.credits :if={@info} item={@info.item} people={@people} id="movie-credits" />
    </Layouts.app>
    """
  end

  @impl true
  def mount(%{"id" => id}, _session, socket) do
    {:ok, socket |> assign(:id, parse_id(id)) |> load()}
  end

  @impl true
  def handle_info(:reload, socket), do: {:noreply, load(socket)}

  defp load(socket) do
    info =
      socket.assigns.id && Media.get_watch_info(socket.assigns.current_scope, socket.assigns.id)

    info = if info && info.item.type == :movie, do: info

    socket
    |> assign(:info, info)
    |> assign(:people, if(info, do: Thalia.Metadata.people(info.item.id), else: []))
    |> assign(:page_title, if(info, do: info.item.title, else: "No such movie"))
  end

  defp play_label(item) do
    cond do
      progress(item) -> "Resume"
      item.watch && item.watch.played -> "Watch again"
      true -> "Play"
    end
  end
end

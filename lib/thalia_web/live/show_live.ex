defmodule ThaliaWeb.ShowLive do
  @moduledoc """
  A show: its details, a season picker, and that season's episodes.

  The season is in the URL (`?season=12`) and the tabs use `<.link patch>`, so
  switching seasons calls `handle_params/3` without remounting.
  """
  use ThaliaWeb, :live_view

  on_mount ThaliaWeb.ItemActions

  alias Thalia.Media
  alias ThaliaWeb.ItemActions

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice :if={!@page} id="no-show" title="No such show" />

      <%= if @page do %>
        <.item_hero item={@page.show} id="show-hero">
          <:meta>
            <span :if={@page.show.year}>{@page.show.year}</span>
            <span>{item_subtitle(@page.show)}</span>
            <span :if={@page.show.network}>{@page.show.network}</span>
          </:meta>
          <:actions>
            <.button
              :if={@page.up_next}
              id="play-next"
              variant="primary"
              navigate={~p"/watch/#{@page.up_next.episode.id}"}
            >
              <.icon name="hero-play-solid" class="size-4" />{play_label(@page)}
            </.button>
            <.item_menu
              id="show-menu"
              size="large"
              label={"More actions for #{@page.show.title}"}
              actions={ItemActions.menu(assigns, @page.show, "show")}
            />
          </:actions>
        </.item_hero>

        <nav
          :if={length(@page.seasons) > 1}
          id="season-tabs"
          class="flex gap-1 overflow-x-auto border-b border-line px-[clamp(16px,4vw,48px)]"
          aria-label="Seasons"
        >
          <.link
            :for={season <- @page.seasons}
            patch={~p"/shows/#{@page.show.id}?season=#{season.id}"}
            replace
            aria-current={@page.season && season.id == @page.season.id && "page"}
            class={[
              "-mb-px shrink-0 border-b-2 px-4 py-2 text-sm transition",
              if(@page.season && season.id == @page.season.id,
                do: "border-accent text-ink",
                else: "border-transparent text-muted hover:text-ink"
              )
            ]}
          >
            {season_label(season)}
          </.link>
        </nav>

        <header
          :if={@page.season}
          class="flex items-center justify-between gap-4 px-[clamp(16px,4vw,48px)] pt-6 pb-2"
        >
          <div>
            <h2 class="font-display text-xl">{season_label(@page.season)}</h2>
            <p class="text-sm text-muted">
              {pluralize(length(@page.episodes), "episode")}{if @page.season.year,
                do: " · #{@page.season.year}"}
            </p>
          </div>
          <.item_menu
            id="season-menu"
            label={"More actions for #{season_label(@page.season)}"}
            actions={ItemActions.menu(assigns, @page.season, "season")}
          />
        </header>

        <p
          :if={@page.episodes == []}
          id="no-episodes"
          class="px-[clamp(16px,4vw,48px)] py-6 text-sm text-muted"
        >
          No episodes scanned yet.
        </p>
        <ol id="episodes">
          <.episode_row
            :for={episode <- @page.episodes}
            id={"episode-#{episode.id}"}
            episode={episode}
            show={@page.show}
            next?={@page.up_next && @page.up_next.episode.id == episode.id}
          />
        </ol>
      <% end %>
    </Layouts.app>
    """
  end

  @impl true
  def mount(%{"id" => id}, _session, socket) do
    {:ok, assign(socket, id: parse_id(id), season_id: nil)}
  end

  @impl true
  def handle_params(params, _uri, socket) do
    {:noreply, socket |> assign(:season_id, parse_id(params["season"])) |> load()}
  end

  @impl true
  def handle_info(:reload, socket), do: {:noreply, load(socket)}

  defp load(%{assigns: %{id: nil}} = socket),
    do: assign(socket, page: nil, page_title: "No such show")

  defp load(socket) do
    %{current_scope: scope, id: id, season_id: season_id} = socket.assigns
    page = Media.get_show_page(scope, id, season_id)

    socket
    |> assign(:page, page)
    |> assign(:page_title, if(page, do: page.show.title, else: "No such show"))
  end

  # "Play S1E1 · Pilot", "Resume S2E4 · …", "Play next S2E5 · …"
  defp play_label(%{up_next: %{episode: episode}, show: show}) do
    verb =
      cond do
        progress(episode) -> "Resume"
        show.watch && show.watch.last_played_at -> "Play next"
        true -> "Play"
      end

    label = episode_label(episode) |> String.replace(" · ", "")
    Enum.join(Enum.reject(["#{verb} #{label}", episode.title], &(&1 == "")), " · ")
  end
end

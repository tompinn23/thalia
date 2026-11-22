defmodule ThaliaWeb.PlayLive do
  @moduledoc """
  A show's play button (`/play/:id`): goes straight to the episode in progress
  or the next unwatched one, else to the show page.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Media

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice id="cant-play" title="Can't play this show" />
    </Layouts.app>
    """
  end

  @impl true
  def mount(%{"id" => id}, _session, socket) do
    page = (id = parse_id(id)) && Media.get_show_page(socket.assigns.current_scope, id, nil)

    case page do
      %{up_next: %{episode: episode}} ->
        {:ok, push_navigate(socket, to: ~p"/watch/#{episode.id}")}

      %{show: show} ->
        {:ok, push_navigate(socket, to: ~p"/shows/#{show.id}")}

      nil ->
        {:ok, assign(socket, :page_title, "Can't play this show")}
    end
  end
end

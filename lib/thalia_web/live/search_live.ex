defmodule ThaliaWeb.SearchLive do
  @moduledoc """
  Search results. The query lives in the URL (`/search?q=…`): typing patches
  the URL, and `handle_params/3` runs the search, so results are shareable and
  Back works.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Media

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.page_header title="Search">
        <:meta>
          <%= cond do %>
            <% @query == "" -> %>
              Type a title.
            <% @total == 0 -> %>
              Nothing matches “{@query}”.
            <% true -> %>
              {pluralize(@total, "result")} for “{@query}”
          <% end %>
        </:meta>
        <:actions>
          <.form
            for={@form}
            id="search-form"
            phx-change="search"
            phx-submit="search"
            class="w-full max-w-md"
          >
            <.input
              field={@form[:q]}
              type="search"
              placeholder="Title"
              autocomplete="off"
              phx-debounce="250"
              phx-mounted={JS.focus()}
            />
          </.form>
        </:actions>
      </.page_header>

      <ul
        id="search-results"
        phx-update="stream"
        class="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-x-4 gap-y-6 px-[clamp(16px,4vw,48px)]"
      >
        <li :for={{dom_id, item} <- @streams.results} id={dom_id}>
          <.poster_card item={item} />
        </li>
      </ul>
    </Layouts.app>
    """
  end

  @impl true
  def mount(_params, _session, socket) do
    {:ok, stream(socket, :results, [])}
  end

  @impl true
  def handle_params(params, _uri, socket) do
    query = String.trim(params["q"] || "")

    %{items: items, total: total} =
      if query == "",
        do: %{items: [], total: 0},
        else: Media.search(socket.assigns.current_scope, query, limit: 120)

    {:noreply,
     socket
     |> assign(query: query, total: total, form: to_form(%{"q" => query}))
     |> assign(:page_title, if(query == "", do: "Search", else: "#{query} · Search"))
     |> stream(:results, items, reset: true)}
  end

  @impl true
  def handle_event("search", %{"q" => q}, socket) do
    {:noreply, push_patch(socket, to: ~p"/search?#{[q: q]}", replace: true)}
  end
end

defmodule ThaliaWeb.LibraryLive do
  @moduledoc """
  Every show and movie in a library by title, loading more as you scroll.

  The grid is a stream: each page is appended with `stream/3` and LiveView
  forgets the items once they're sent, so a huge library doesn't sit in
  memory. `phx-viewport-bottom` asks for the next page as the end of the grid
  comes into view.
  """
  use ThaliaWeb, :live_view

  alias Thalia.Media

  @page_size 60

  @impl true
  def render(assigns) do
    ~H"""
    <Layouts.app flash={@flash} current_scope={@current_scope} nav={@nav}>
      <.notice :if={!@library} id="no-library" title="No such library" />

      <%= if @library do %>
        <.page_header title={@library.name}>
          <:meta>{pluralize(@total, "title")}</:meta>
        </.page_header>

        <p :if={@total == 0} id="library-empty" class="px-[clamp(16px,4vw,48px)] text-sm text-muted">
          Nothing scanned yet.
        </p>
        <ul
          id="library-items"
          phx-update="stream"
          phx-viewport-bottom={@loaded < @total && "load_more"}
          class="grid grid-cols-[repeat(auto-fill,minmax(10rem,1fr))] gap-x-4 gap-y-6 px-[clamp(16px,4vw,48px)]"
        >
          <li :for={{dom_id, item} <- @streams.items} id={dom_id}>
            <.poster_card item={item} />
          </li>
        </ul>
      <% end %>
    </Layouts.app>
    """
  end

  @impl true
  def mount(%{"id" => id}, _session, socket) do
    scope = socket.assigns.current_scope
    library = (id = parse_id(id)) && Media.get_library(scope, id)

    if library do
      page = Media.list_library_items(scope, library.id, offset: 0, limit: @page_size)

      {:ok,
       socket
       |> assign(page_title: library.name, library: library, total: page.total)
       |> assign(:loaded, length(page.items))
       |> stream(:items, page.items)}
    else
      {:ok, assign(socket, page_title: "No such library", library: nil)}
    end
  end

  @impl true
  def handle_event("load_more", _params, socket) do
    %{library: library, loaded: loaded} = socket.assigns

    page =
      Media.list_library_items(socket.assigns.current_scope, library.id,
        offset: loaded,
        limit: @page_size
      )

    # A short page means the library shrank since it was counted: that's all.
    total = if length(page.items) < @page_size, do: loaded + length(page.items), else: page.total

    {:noreply,
     socket
     |> assign(loaded: loaded + length(page.items), total: total)
     |> stream(:items, page.items)}
  end
end

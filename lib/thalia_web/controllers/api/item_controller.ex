defmodule ThaliaWeb.API.ItemController do
  @moduledoc """
  Items, for browsing (`library:read`):

    * `GET /api/v1/libraries/:libraryId/items` (`listLibraryItems`): a library's shows and
      movies, filtered and sorted before paging
    * `GET /api/v1/items/:itemId` (`getItem`): an `ItemDetail`
    * `GET /api/v1/items/:itemId/children` (`listItemChildren`), `.../episodes`
      (`listItemEpisodes`), `.../files` (`listItemFiles`)
    * `GET /api/v1/search/:query` (`search`)

  The shape of every API action: check the params, call the context with the
  caller's scope, render with a `*JSON` module. Failures fall through to
  `ThaliaWeb.API.FallbackController`.
  """
  use ThaliaWeb, :controller

  import Ecto.Changeset

  alias Thalia.Media
  alias ThaliaWeb.API.{MediaFileJSON, Params}

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  action_fallback ThaliaWeb.API.FallbackController

  # The spec's `security: [{bearer: [library:read]}]` for these operations.
  plug :require_scope, "library:read"

  def index(conn, params) do
    scope = conn.assigns.current_scope

    with {:ok, opts} <- list_params(params),
         {:ok, library_id} <- Params.id(params["libraryId"]),
         %Media.Library{} = library <- Media.get_library(scope, library_id) do
      page = Media.list_library_items(scope, library.id, opts)
      render(conn, :index, page: page)
    end
  end

  def show(conn, %{"itemId" => item_id}) do
    with {:ok, id} <- Params.id(item_id),
         %{} = detail <- Media.get_item_detail(conn.assigns.current_scope, id) do
      render(conn, :detail, detail: detail)
    end
  end

  def children(conn, %{"itemId" => item_id} = params) do
    with {:ok, id} <- Params.id(item_id),
         {:ok, page} <- Params.page(params),
         {:ok, page} <- Media.list_children(conn.assigns.current_scope, id, page) do
      render(conn, :index, page: page)
    end
  end

  def episodes(conn, %{"itemId" => item_id} = params) do
    with {:ok, id} <- Params.id(item_id),
         {:ok, page} <- Params.page(params),
         {:ok, page} <- Media.list_episodes(conn.assigns.current_scope, id, page) do
      render(conn, :index, page: page)
    end
  end

  def files(conn, %{"itemId" => item_id}) do
    with {:ok, id} <- Params.id(item_id),
         {:ok, files} <- Media.list_files(conn.assigns.current_scope, id) do
      conn |> put_view(json: MediaFileJSON) |> render(:index, files: files)
    end
  end

  def book(conn, %{"itemId" => item_id}) do
    with {:ok, id} <- Params.id(item_id),
         %{} = book <- Media.get_book(conn.assigns.current_scope, id) || {:error, :not_found} do
      render(conn, :book, book: book)
    end
  end

  def search(conn, %{"query" => query} = params) do
    with {:ok, page} <- Params.page(params) do
      render(conn, :index, page: Media.search(conn.assigns.current_scope, query, page))
    end
  end

  # The query string, checked against the spec's parameters. A schemaless
  # changeset: types for each param, then the same validations a schema would use.
  @types %{
    limit: :integer,
    offset: :integer,
    sort: :string,
    watch: :string,
    genre: :string,
    year: :integer
  }
  @sorts %{
    "title" => :title,
    "title-desc" => :title_desc,
    "recent" => :recent,
    "year-desc" => :year_desc
  }
  @watch %{"all" => :all, "watched" => :watched, "unwatched" => :unwatched}

  defp list_params(params) do
    {%{limit: 100, offset: 0, sort: "title", watch: "all"}, @types}
    |> cast(params, Map.keys(@types))
    |> validate_number(:limit, greater_than_or_equal_to: 1, less_than_or_equal_to: 500)
    |> validate_number(:offset, greater_than_or_equal_to: 0)
    |> validate_inclusion(:sort, Map.keys(@sorts))
    |> validate_inclusion(:watch, Map.keys(@watch))
    |> validate_length(:genre, min: 1, max: 200)
    |> validate_number(:year, greater_than_or_equal_to: 1, less_than_or_equal_to: 9999)
    |> apply_action(:validate)
    |> case do
      {:ok, p} ->
        opts = [limit: p.limit, offset: p.offset, sort: @sorts[p.sort], watch: @watch[p.watch]]
        {:ok, opts ++ Enum.reject([genre: p[:genre], year: p[:year]], &is_nil(elem(&1, 1)))}

      error ->
        error
    end
  end
end

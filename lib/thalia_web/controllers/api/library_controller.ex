defmodule ThaliaWeb.API.LibraryController do
  @moduledoc """
  Libraries, for browsing (`library:read`):

    * `GET /api/v1/libraries` (`listLibraries`): all of them, by name
    * `GET /api/v1/libraries/:libraryId` (`getLibrary`)
    * `GET /api/v1/libraries/:libraryId/filters` (`libraryFilters`): the genres and years to filter by
    * `GET /api/v1/libraries/:libraryId/recent` (`listRecentlyAdded`): shows and movies, newest first
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Media
  alias ThaliaWeb.API.{ItemJSON, Params}

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "library:read"

  def index(conn, _params),
    do: render(conn, :index, libraries: Media.list_libraries(conn.assigns.current_scope))

  def show(conn, %{"libraryId" => id}) do
    with {:ok, library} <- library(conn, id), do: render(conn, :show, library: library)
  end

  def filters(conn, %{"libraryId" => id}) do
    with {:ok, library} <- library(conn, id) do
      render(conn, :filters,
        filters: Media.library_filters(conn.assigns.current_scope, library.id)
      )
    end
  end

  def recent(conn, %{"libraryId" => id} = params) do
    scope = conn.assigns.current_scope

    with {:ok, page} <- Params.page(params),
         {:ok, library} <- library(conn, id) do
      conn
      |> put_view(json: ItemJSON)
      |> render(:index,
        page: Media.list_library_items(scope, library.id, [sort: :recent] ++ page)
      )
    end
  end

  defp library(conn, param) do
    with {:ok, id} <- Params.id(param),
         %Media.Library{} = library <- Media.get_library(conn.assigns.current_scope, id) do
      {:ok, library}
    end
  end
end

defmodule ThaliaWeb.API.LibraryManageController do
  @moduledoc """
  Changing libraries (`library:manage`, `Thalia.Libraries`):

    * `POST /api/v1/libraries` (`createLibrary`)
    * `PUT /api/v1/libraries/:libraryId/naming` (`setNaming`) and `.../settings`
      (`setLibrarySettings`): each replaced as a whole
    * `POST /api/v1/libraries/:libraryId/roots` (`addRoot`) and
      `DELETE /api/v1/libraries/:libraryId/roots/:rootId` (`removeRoot`): each starts a scan
    * `POST /api/v1/libraries/:libraryId/trickplay` (`queueTrickplay`)

  A folder overlapping one a library already reads is 409, as is removing a library's only
  folder and queueing trickplay while it's turned off. Not here:
  `POST /api/v1/libraries/:libraryId/segments`, since intro and credits detection only runs in
  its nightly window (`Thalia.Segments.Queue`).
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Libraries
  alias ThaliaWeb.API.{LibraryJSON, Params}

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "library:manage"
  plug :put_view, json: LibraryJSON

  def create(conn, params) do
    attrs = %{
      "name" => params["name"],
      "type" => params["type"],
      "roots" => params["roots"] || [],
      "naming" => naming(params["naming"]),
      "scan_interval_minutes" => params["scanIntervalMinutes"],
      "auto_trickplay" => params["autoTrickplay"] || false
    }

    with {:ok, library} <- overlap_or(Libraries.create_library(scope(conn), attrs)) do
      conn |> put_status(:created) |> render(:show, library: library)
    end
  end

  def naming(conn, %{"libraryId" => library_id} = params) do
    with {:ok, id} <- Params.id(library_id),
         {:ok, library} <- Libraries.update_naming(scope(conn), id, naming(params)) do
      render(conn, :show, library: library)
    end
  end

  def settings(conn, %{"libraryId" => library_id} = params) do
    attrs = %{
      scan_interval_minutes: params["scanIntervalMinutes"],
      auto_trickplay: Map.get(params, "autoTrickplay", false)
    }

    with {:ok, id} <- Params.id(library_id),
         {:ok, library} <- Libraries.update_automation(scope(conn), id, attrs) do
      render(conn, :show, library: library)
    end
  end

  def add_root(conn, %{"libraryId" => library_id, "path" => path}) when is_binary(path) do
    with {:ok, id} <- Params.id(library_id),
         {:ok, library} <- overlap_or(Libraries.add_root(scope(conn), id, path)) do
      conn |> put_status(:created) |> render(:show, library: library)
    end
  end

  def add_root(_conn, _params), do: {:error, {:bad_request, "path is required"}}

  def remove_root(conn, %{"libraryId" => library_id, "rootId" => root_id}) do
    with {:ok, id} <- Params.id(library_id),
         {:ok, root} <- Params.id(root_id),
         {:ok, library} <- Libraries.remove_root(scope(conn), id, root) do
      render(conn, :show, library: library)
    end
  end

  def trickplay(conn, %{"libraryId" => library_id}) do
    with {:ok, id} <- Params.id(library_id),
         {:ok, queued} <- Libraries.queue_trickplay(scope(conn), id) do
      conn |> put_status(:accepted) |> json(%{queued: queued})
    end
  end

  # The spec's camelCase Naming as the schema's; null stays null (the built-in patterns).
  defp naming(nil), do: nil

  defp naming(%{} = naming) do
    %{
      show_folder: naming["showFolder"],
      season_folder: naming["seasonFolder"],
      episode: naming["episode"],
      movie_folder: naming["movieFolder"],
      movie_file: naming["movieFile"]
    }
  end

  # A folder overlapping another library's is 409, as the spec has it; other invalid input 400.
  defp overlap_or({:error, %Ecto.Changeset{} = changeset} = error) do
    overlaps =
      for {_field, {message, opts}} <- changeset.errors,
          opts[:validation] == :overlap,
          do: message

    if overlaps == [], do: error, else: {:error, {:conflict, Enum.join(overlaps, "; ")}}
  end

  defp overlap_or(result), do: result

  defp scope(conn), do: conn.assigns.current_scope
end

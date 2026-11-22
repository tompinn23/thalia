defmodule ThaliaWeb.API.ItemController do
  @moduledoc """
  `GET /api/v1/libraries/:libraryId/items` (`listLibraryItems` in
  priv/openapi.yaml): a library's top-level items, filtered and sorted
  before paging.

  The shape of every API action: check the params, call the context with the
  caller's scope, render with a `*JSON` module. Failures fall through to
  `ThaliaWeb.API.FallbackController`.
  """
  use ThaliaWeb, :controller

  import Ecto.Changeset

  alias Thalia.Media

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  action_fallback ThaliaWeb.API.FallbackController

  # The spec's `security: [{bearer: [library:read]}]` for this operation.
  plug :require_scope, "library:read"

  def index(conn, params) do
    scope = conn.assigns.current_scope

    with {:ok, opts} <- list_params(params),
         {:ok, library_id} <- id(params["libraryId"]),
         %Media.Library{} = library <- Media.get_library(scope, library_id) do
      page = Media.list_library_items(scope, library.id, opts)
      render(conn, :index, page: page)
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

  defp id(param) do
    case ThaliaWeb.MediaHelpers.parse_id(param) do
      nil -> {:error, :not_found}
      id -> {:ok, id}
    end
  end
end

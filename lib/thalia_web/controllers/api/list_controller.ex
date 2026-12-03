defmodule ThaliaWeb.API.ListController do
  @moduledoc """
  Collections and playlists (`Thalia.Lists`): `/api/v1/collections` and `/api/v1/playlists`,
  the router saying which (`assigns: %{kind: :collection | :playlist}`). For each:

    * `GET /` (`listCollections`, `listPlaylists`), `POST /` (`create...`)
    * `GET`, `PATCH`, `DELETE /:listId` (`get...`, `update...`, `delete...`)
    * `GET /:listId/items` (`list...Items`): an `ItemPage`, in the list's order
    * `POST /:listId/items` (`addTo...`), `DELETE /:listId/items/:itemId` (`removeFrom...`)
    * playlists only: `PUT /:listId/items` (`setPlaylistItems`), every item in order

  Collections are everybody's: reading them takes `library:read`, changing them
  `library:manage` (and an admin). Playlists are their owner's, and need no scope.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Lists
  alias ThaliaWeb.API.{ItemJSON, Params}

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_list_scope
  plug :put_view, json: ThaliaWeb.API.ItemListJSON

  def index(conn, _params),
    do:
      render(conn, :index, lists: Lists.list_lists(conn.assigns.current_scope, conn.assigns.kind))

  def create(conn, params) do
    %{current_scope: scope, kind: kind} = conn.assigns

    with {:ok, list} <- Lists.create_list(scope, kind, params["name"] || ""),
         {:ok, list} <- details(conn, list.id, Map.take(params, ["overview"])) do
      conn |> put_status(:created) |> render(:show, list: list)
    end
  end

  def show(conn, %{"listId" => list_id}) do
    with {:ok, %{list: list}} <- get(conn, list_id), do: render(conn, :show, list: list)
  end

  def update(conn, %{"listId" => list_id} = params) do
    with {:ok, id} <- Params.id(list_id),
         {:ok, list} <- details(conn, id, Map.take(params, ["name", "overview"])) do
      render(conn, :show, list: list)
    end
  end

  def delete(conn, %{"listId" => list_id}) do
    %{current_scope: scope, kind: kind} = conn.assigns

    with {:ok, id} <- Params.id(list_id),
         :ok <- Lists.delete_list(scope, kind, id) do
      send_resp(conn, 204, "")
    end
  end

  def items(conn, %{"listId" => list_id} = params) do
    with {:ok, page} <- Params.page(params),
         {:ok, %{items: items}} <- get(conn, list_id) do
      page = %{
        items: Enum.slice(items, page[:offset], page[:limit]),
        total: length(items),
        limit: page[:limit],
        offset: page[:offset]
      }

      conn |> put_view(json: ItemJSON) |> render(:index, page: page)
    end
  end

  def add_items(conn, %{"listId" => list_id} = params) do
    %{current_scope: scope, kind: kind} = conn.assigns

    with {:ok, id} <- Params.id(list_id),
         {:ok, item_ids} <- item_ids(params),
         {:ok, %{added: added, list: list}} <- Lists.add_items(scope, kind, id, item_ids) do
      json(conn, %{added: added, list: ThaliaWeb.API.ItemListJSON.data(list)})
    end
  end

  def set_items(conn, %{"listId" => list_id} = params) do
    with {:ok, id} <- Params.id(list_id),
         {:ok, item_ids} <- item_ids(params),
         {:ok, list} <- Lists.set_items(conn.assigns.current_scope, id, item_ids) do
      render(conn, :show, list: list)
    end
  end

  def remove_item(conn, %{"listId" => list_id, "itemId" => item_id}) do
    %{current_scope: scope, kind: kind} = conn.assigns

    with {:ok, id} <- Params.id(list_id),
         {:ok, item_id} <- Params.id(item_id),
         :ok <- Lists.remove_item(scope, kind, id, item_id) do
      send_resp(conn, 204, "")
    end
  end

  defp get(conn, list_id) do
    %{current_scope: scope, kind: kind} = conn.assigns

    with {:ok, id} <- Params.id(list_id),
         %{} = list <- Lists.get_list(scope, kind, id) do
      {:ok, list}
    end
  end

  # The spec's ListDetails: name and/or overview.
  defp details(conn, id, attrs) do
    %{current_scope: scope, kind: kind} = conn.assigns
    Lists.update_list(scope, kind, id, attrs)
  end

  # The spec's ListMembers.
  defp item_ids(%{"itemIds" => ids}) when is_list(ids) and length(ids) <= 5000 do
    if Enum.all?(ids, &is_integer/1),
      do: {:ok, ids},
      else: {:error, {:bad_request, "itemIds must be item ids (integers)"}}
  end

  defp item_ids(_params),
    do: {:error, {:bad_request, "itemIds must be a list of up to 5000 item ids"}}

  @reads [:index, :show, :items]

  defp require_list_scope(%{assigns: %{kind: :collection}} = conn, _opts) do
    if action_name(conn) in @reads,
      do: require_scope(conn, "library:read"),
      else: require_scope(conn, "library:manage")
  end

  defp require_list_scope(%{assigns: %{kind: :playlist}} = conn, _opts), do: conn
end

defmodule ThaliaWeb.API.ItemListJSON do
  @moduledoc "`Thalia.Lists.ItemList` as the API's `ItemList` (a collection or a playlist)."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Lists.ItemList

  def index(%{lists: lists}), do: Enum.map(lists, &data/1)
  def show(%{list: list}), do: data(list)

  def data(%ItemList{} = list) do
    %{
      id: list.id,
      kind: enum(list.kind),
      ownerId: list.owner_id,
      name: list.name,
      overview: list.overview,
      source: enum(list.source),
      itemCount: list.item_count,
      coverItemIds: list.cover_item_ids,
      createdAt: datetime(list.created_at),
      updatedAt: datetime(list.updated_at)
    }
  end
end

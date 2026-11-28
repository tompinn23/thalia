defmodule Thalia.Lists do
  @moduledoc """
  Collections (shared, curated by admins) and playlists (each user's own,
  ordered). See `Thalia.Lists.ItemList`.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Lists.ItemList
  alias Thalia.Media.Item
  alias Thalia.Stub

  @type kind :: :collection | :playlist

  @doc "Every collection, or the user's playlists."
  @spec list_lists(Scope.t(), kind()) :: [ItemList.t()]
  def list_lists(%Scope{} = _scope, _kind), do: Stub.reply([])

  @doc "A list and its items, in order, or nil."
  @spec get_list(Scope.t(), kind(), integer()) :: %{list: ItemList.t(), items: [Item.t()]} | nil
  def get_list(%Scope{} = _scope, _kind, _id), do: Stub.reply(nil)

  @spec create_list(Scope.t(), kind(), String.t()) ::
          {:ok, ItemList.t()} | {:error, :not_implemented | Ecto.Changeset.t()}
  def create_list(%Scope{} = _scope, _kind, _name), do: Stub.not_implemented()

  @doc "Changes `\"name\"` and/or `\"overview\"`."
  @spec update_list(Scope.t(), kind(), integer(), map()) ::
          {:ok, ItemList.t()} | {:error, :not_implemented | :not_found | Ecto.Changeset.t()}
  def update_list(%Scope{} = _scope, _kind, _id, _attrs), do: Stub.not_implemented()

  @spec delete_list(Scope.t(), kind(), integer()) :: :ok | {:error, :not_implemented | :not_found}
  def delete_list(%Scope{} = _scope, _kind, _id), do: Stub.not_implemented()

  @doc """
  Adds items to the end of a list, skipping ones already in it. Returns how
  many were new. Collections that follow TMDB refuse (`{:error, :follows_tmdb}`).
  """
  @spec add_items(Scope.t(), kind(), integer(), [integer()]) ::
          {:ok, %{added: non_neg_integer(), list: ItemList.t()}}
          | {:error, :not_implemented | :not_found | :follows_tmdb}
  def add_items(%Scope{} = _scope, _kind, _id, _item_ids), do: Stub.not_implemented()

  @spec remove_item(Scope.t(), kind(), integer(), integer()) ::
          :ok | {:error, :not_implemented | :not_found | :follows_tmdb}
  def remove_item(%Scope{} = _scope, _kind, _id, _item_id), do: Stub.not_implemented()

  @doc """
  Sets what's in a playlist, and in what order: the whole list of item ids.
  Use it to reorder, or to remove several at once.
  """
  @spec set_items(Scope.t(), integer(), [integer()]) ::
          {:ok, ItemList.t()} | {:error, :not_implemented | :not_found}
  def set_items(%Scope{} = _scope, _playlist_id, _item_ids), do: Stub.not_implemented()
end

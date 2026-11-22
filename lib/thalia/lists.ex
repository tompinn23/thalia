defmodule Thalia.Lists do
  @moduledoc """
  Collections (shared, curated by admins) and playlists (each user's own,
  ordered).

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.

  A list is a map:

      %{
        id: 1,
        kind: :collection | :playlist,
        name: "Studio Ghibli",
        overview: nil,
        source: :manual | :tmdb,   # :tmdb lists follow TMDB and can't be edited by hand
        item_count: 23,
        cover_item_ids: [12, 40, 41, 77]  # up to four posters for the card
      }
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub
  alias Thalia.Media.Item

  @type kind :: :collection | :playlist
  @type list_entry :: %{
          id: integer(),
          kind: kind(),
          name: String.t(),
          overview: String.t() | nil,
          source: :manual | :tmdb,
          item_count: non_neg_integer(),
          cover_item_ids: [integer()]
        }

  @doc "Every collection, or the user's playlists."
  @spec list_lists(Scope.t(), kind()) :: [list_entry()]
  def list_lists(%Scope{} = _scope, _kind), do: Stub.reply([])

  @doc "A list and its items, or nil."
  @spec get_list(Scope.t(), kind(), integer()) :: %{list: list_entry(), items: [Item.t()]} | nil
  def get_list(%Scope{} = _scope, _kind, _id), do: Stub.reply(nil)

  @spec create_list(Scope.t(), kind(), String.t()) :: {:ok, list_entry()} | {:error, term()}
  def create_list(%Scope{} = _scope, _kind, _name), do: Stub.not_implemented()

  @spec update_list(Scope.t(), kind(), integer(), map()) :: {:ok, list_entry()} | {:error, term()}
  def update_list(%Scope{} = _scope, _kind, _id, _attrs), do: Stub.not_implemented()

  @spec delete_list(Scope.t(), kind(), integer()) :: :ok | {:error, term()}
  def delete_list(%Scope{} = _scope, _kind, _id), do: Stub.not_implemented()

  @spec add_item(Scope.t(), kind(), integer(), integer()) :: :ok | {:error, term()}
  def add_item(%Scope{} = _scope, _kind, _id, _item_id), do: Stub.not_implemented()

  @spec remove_item(Scope.t(), kind(), integer(), integer()) :: :ok | {:error, term()}
  def remove_item(%Scope{} = _scope, _kind, _id, _item_id), do: Stub.not_implemented()

  @doc "Moves an item in a playlist by `by` places (-1 earlier, 1 later)."
  @spec move_item(Scope.t(), integer(), integer(), integer()) :: :ok | {:error, term()}
  def move_item(%Scope{} = _scope, _playlist_id, _item_id, _by), do: Stub.not_implemented()
end

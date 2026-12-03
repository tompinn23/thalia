defmodule Thalia.Lists.ItemList do
  @moduledoc """
  A collection (shared, curated by admins) or a playlist (one user's, ordered).
  Renders as the API's `ItemList` schema. Its items are rows of `item_list_items`,
  in `position` order.
  """

  use Ecto.Schema
  import Ecto.Changeset

  # id and name are nil on a list not yet inserted, which changeset/2 is given.
  @type t :: %__MODULE__{
          id: integer() | nil,
          kind: :collection | :playlist,
          owner_id: integer() | nil,
          name: String.t() | nil,
          overview: String.t() | nil,
          source: :manual | :tmdb,
          external_id: String.t() | nil,
          item_count: non_neg_integer(),
          cover_item_ids: [integer()],
          created_at: DateTime.t() | nil,
          updated_at: DateTime.t() | nil
        }

  # owner_id: playlists, whose it is; nil for collections.
  # source: :tmdb lists follow a TMDB collection (external_id) and can't be changed by hand.
  # item_count, cover_item_ids: computed when loading (see Thalia.Lists); the first few
  # items, for the artwork.
  schema "item_lists" do
    field :kind, Ecto.Enum, values: [:collection, :playlist]
    field :owner_id, :id
    field :name, :string
    field :overview, :string
    field :source, Ecto.Enum, values: [:manual, :tmdb], default: :manual
    field :external_id, :string
    field :item_count, :integer, virtual: true, default: 0
    field :cover_item_ids, {:array, :integer}, virtual: true, default: []

    timestamps(type: :utc_datetime, inserted_at: :created_at)
  end

  @max_name 200

  @doc "Validates `\"name\"` (1-#{@max_name} characters) and `\"overview\"` (blank clears it)."
  @spec changeset(t(), map()) :: Ecto.Changeset.t()
  def changeset(list, attrs) do
    list
    |> cast(attrs, [:name, :overview])
    |> update_change(:name, &String.trim/1)
    |> validate_required([:name])
    |> validate_length(:name, max: @max_name)
  end
end

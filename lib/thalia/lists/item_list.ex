defmodule Thalia.Lists.ItemList do
  @moduledoc """
  A collection (shared, curated by admins) or a playlist (one user's, ordered).
  Renders as the API's `ItemList` schema.
  """

  @type t :: %__MODULE__{
          id: integer(),
          kind: :collection | :playlist,
          owner_id: integer() | nil,
          name: String.t(),
          overview: String.t() | nil,
          source: :manual | :tmdb,
          item_count: non_neg_integer(),
          cover_item_ids: [integer()],
          created_at: DateTime.t() | nil,
          updated_at: DateTime.t() | nil
        }

  # owner_id: playlists, whose it is; nil for collections.
  # source: :tmdb lists follow a TMDB collection and can't be changed by hand.
  # item_count: what the requester may see. cover_item_ids: the first few, for the artwork.
  defstruct id: nil,
            kind: :playlist,
            owner_id: nil,
            name: "",
            overview: nil,
            source: :manual,
            item_count: 0,
            cover_item_ids: [],
            created_at: nil,
            updated_at: nil
end

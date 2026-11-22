defmodule Thalia.Media.Item do
  @moduledoc """
  Something in a library: a movie, or a show with its seasons and episodes.

  Shows, seasons and episodes form a tree through `parent_id`:
  an episode's parent is its season, a season's parent is its show.

  Like `Thalia.Media.Library`, this is a plain struct you will probably
  replace with an `Ecto.Schema` (`items` table, `belongs_to :parent`).
  """

  alias Thalia.Media.WatchState

  @type item_type :: :movie | :show | :season | :episode
  @type image_kind :: :backdrop | :banner | :logo | :poster | :thumb

  @type t :: %__MODULE__{
          id: integer(),
          library_id: integer(),
          parent_id: integer() | nil,
          type: item_type(),
          title: String.t(),
          year: integer() | nil,
          season_number: integer() | nil,
          episode_number: integer() | nil,
          added_at: DateTime.t() | nil,
          duration_ms: non_neg_integer() | nil,
          child_count: non_neg_integer(),
          episode_count: non_neg_integer() | nil,
          images: [image_kind()],
          overview: String.t() | nil,
          genres: [String.t()],
          rating: float() | nil,
          air_date: Date.t() | nil,
          network: String.t() | nil,
          watch: WatchState.t() | nil
        }

  # images: which artwork kinds exist, so templates can skip missing ones.
  # child_count: seasons of a show, episodes of a season.
  # watch: the current user's progress, nil when not loaded.
  defstruct id: nil,
            library_id: nil,
            parent_id: nil,
            type: :movie,
            title: "",
            year: nil,
            season_number: nil,
            episode_number: nil,
            added_at: nil,
            duration_ms: nil,
            child_count: 0,
            episode_count: nil,
            images: [],
            overview: nil,
            genres: [],
            rating: nil,
            air_date: nil,
            network: nil,
            watch: nil
end

defmodule Thalia.Media.Item do
  @moduledoc """
  Something in a library: a movie, or a show with its seasons and episodes.
  Renders as the API's `Item` schema (see `ThaliaWeb.API.ItemJSON`).

  Shows, seasons and episodes form a tree through `parent_id`: an episode's
  parent is its season, a season's parent is its show.

  This is a plain struct for now. When you build the backend it will probably
  become an `Ecto.Schema` (an `items` table with `belongs_to :parent`); keep the
  field names and the templates and JSON views keep working.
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
          sort_title: String.t(),
          year: integer() | nil,
          season_number: integer() | nil,
          episode_number: integer() | nil,
          imdb_id: String.t() | nil,
          tmdb_id: String.t() | nil,
          tvdb_id: String.t() | nil,
          added_at: DateTime.t() | nil,
          updated_at: DateTime.t() | nil,
          content_updated_at: DateTime.t() | nil,
          child_count: non_neg_integer(),
          episode_count: non_neg_integer() | nil,
          duration_ms: non_neg_integer() | nil,
          images: [image_kind()],
          overview: String.t() | nil,
          genres: [String.t()],
          rating: float() | nil,
          air_date: Date.t() | nil,
          network: String.t() | nil,
          watch: WatchState.t() | nil
        }

  # sort_title: lower case, accents folded, leading article dropped ("The Office" -> "office").
  # added_at: when the first file was written (a show's: its earliest episode's).
  # updated_at: when the scanner last touched it.
  # content_updated_at: when the newest file was written; "recently added" orders by it.
  # child_count: seasons of a show, episodes of a season; 0 for movies and episodes.
  # episode_count: episodes of a show or season; nil for movies and episodes.
  # duration_ms: movies and episodes, the longest of their files.
  # images: which artwork kinds exist, alphabetically.
  # rating: 0.0..10.0. air_date: first aired, or released (movies).
  # network: TV network, or a movie's studio.
  # watch: the current user's progress; nil when not loaded.
  defstruct id: nil,
            library_id: nil,
            parent_id: nil,
            type: :movie,
            title: "",
            sort_title: "",
            year: nil,
            season_number: nil,
            episode_number: nil,
            imdb_id: nil,
            tmdb_id: nil,
            tvdb_id: nil,
            added_at: nil,
            updated_at: nil,
            content_updated_at: nil,
            child_count: 0,
            episode_count: nil,
            duration_ms: nil,
            images: [],
            overview: nil,
            genres: [],
            rating: nil,
            air_date: nil,
            network: nil,
            watch: nil
end

defmodule Thalia.Media.Item do
  @moduledoc """
  Something in a library: a movie, a show with its seasons and episodes, or an audiobook.
  Renders as the API's `Item` schema (see `ThaliaWeb.API.ItemJSON`).

  Shows, seasons and episodes form a tree through `parent_id`: an episode's
  parent is its season, a season's parent is its show. Items are written by
  `Thalia.Scanner.Organize`, which finds them again by `key`; files link to them
  through `item_files` (a file holding two episodes links to both).

  An audiobook is one item whatever its files: each file is a part of the book, played one
  after the other (see `Thalia.Audiobooks`), where a movie's files are versions of it.
  """

  use Ecto.Schema

  alias Thalia.Media.{Library, MediaFile, WatchState}
  alias Thalia.Metadata.{Info, Rating}

  @type item_type :: :movie | :show | :season | :episode | :audiobook
  @type image_kind :: :backdrop | :banner | :logo | :poster | :thumb

  @type t :: %__MODULE__{
          id: integer(),
          library_id: integer(),
          parent_id: integer() | nil,
          key: String.t(),
          type: item_type(),
          title: String.t(),
          sort_title: String.t(),
          year: integer() | nil,
          season_number: integer() | nil,
          episode_number: integer() | nil,
          imdb_id: String.t() | nil,
          tmdb_id: String.t() | nil,
          tvdb_id: String.t() | nil,
          author: String.t() | nil,
          narrator: String.t() | nil,
          series: String.t() | nil,
          series_position: float() | nil,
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
          content_rating: String.t() | nil,
          original_title: String.t() | nil,
          status: Info.status() | nil,
          trailer_url: String.t() | nil,
          ratings: [Rating.t()],
          watch: WatchState.t() | nil
        }

  # key: identity within the library, e.g. "show:imdb:tt0436992/season:1" (see Organize.key/2).
  # sort_title: lower case, accents folded, leading article dropped ("The Office" -> "office").
  # added_at: when the first file was written (a show's: its earliest episode's).
  # updated_at: when the scanner last touched it.
  # content_updated_at: when the newest file was written; "recently added" orders by it.
  # child_count: seasons of a show, episodes of a season; 0 for movies and episodes.
  # episode_count: episodes of a show or season; nil for movies and episodes.
  # duration_ms: movies and episodes, the longest of their files; audiobooks, all their parts.
  # author .. series_position: audiobooks only; "Book 2" of a series is series_position 2.0.
  # images: which artwork kinds there are (local files or the providers'), alphabetically.
  # rating: 0.0..10.0. air_date: first aired, or released (movies).
  # network: TV network, or a movie's studio.
  # content_rating .. ratings: as in Thalia.Metadata.Info.
  # watch: the current user's progress; nil when not loaded.
  # Virtual fields are filled by Thalia.Media.ItemQuery: counts and duration are computed,
  # metadata and artwork kinds come from Thalia.Metadata.ItemMetadata, watch is per user.
  schema "items" do
    belongs_to :library, Library
    belongs_to :parent, __MODULE__
    field :key, :string
    field :type, Ecto.Enum, values: [:movie, :show, :season, :episode, :audiobook]
    field :title, :string
    field :sort_title, :string
    field :year, :integer
    field :season_number, :integer
    field :episode_number, :integer
    field :imdb_id, :string
    field :tmdb_id, :string
    field :tvdb_id, :string
    field :author, :string
    field :narrator, :string
    field :series, :string
    field :series_position, :float
    field :content_updated_at, :utc_datetime

    many_to_many :files, MediaFile,
      join_through: "item_files",
      join_keys: [item_id: :id, file_id: :id]

    field :child_count, :integer, virtual: true, default: 0
    field :episode_count, :integer, virtual: true
    field :duration_ms, :integer, virtual: true

    field :images, {:array, Ecto.Enum},
      virtual: true,
      default: [],
      values: [:backdrop, :banner, :logo, :poster, :thumb]

    field :overview, :string, virtual: true
    field :genres, {:array, :string}, virtual: true, default: []
    field :rating, :float, virtual: true
    field :air_date, :date, virtual: true
    field :network, :string, virtual: true
    field :content_rating, :string, virtual: true
    field :original_title, :string, virtual: true
    field :status, Ecto.Enum, virtual: true, values: [:continuing, :ended, :upcoming]
    field :trailer_url, :string, virtual: true
    field :ratings, {:array, :any}, virtual: true, default: []
    field :watch, :any, virtual: true

    timestamps(type: :utc_datetime, inserted_at: :added_at)
  end
end

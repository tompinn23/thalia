defmodule Thalia.Metadata.ItemMetadata do
  @moduledoc """
  What the provider chain knew about one item at its last refresh, merged (earlier
  providers win). Written by `Thalia.Metadata.Refresh`; `Thalia.Media.ItemQuery` loads it
  onto items.

    * `images` - artwork by kind ("poster", "backdrop", ...): a local file's path or a
      provider's URL (see `Thalia.Metadata.Images`)
    * `collection_id`, `collection_name` - a movie's TMDB franchise collection (Radarr)
    * `content_rating`, `original_title`, `status`, `trailer_url`, `ratings`, `people` - as
      in `Thalia.Metadata.Info`. `people` can run to a hundred names, so item queries leave it
      out: ask for it with `Thalia.Metadata.people/1`
    * `sources` - the providers that knew something, in chain order
    * `asked` - the chain when it was fetched; a different chain makes it stale
  """
  use Ecto.Schema

  alias Thalia.Metadata.{Info, Person, Rating}

  @type t :: %__MODULE__{
          item_id: integer(),
          title: String.t() | nil,
          overview: String.t() | nil,
          genres: [String.t()],
          rating: float() | nil,
          air_date: Date.t() | nil,
          network: String.t() | nil,
          imdb_id: String.t() | nil,
          tmdb_id: String.t() | nil,
          tvdb_id: String.t() | nil,
          collection_id: String.t() | nil,
          collection_name: String.t() | nil,
          content_rating: String.t() | nil,
          original_title: String.t() | nil,
          status: Info.status() | nil,
          trailer_url: String.t() | nil,
          ratings: [Rating.t()],
          people: [Person.t()],
          images: %{String.t() => String.t()},
          sources: [String.t()],
          asked: [String.t()],
          fetched_at: DateTime.t()
        }

  @primary_key {:item_id, :id, autogenerate: false}
  schema "item_metadata" do
    field :title, :string
    field :overview, :string
    field :genres, {:array, :string}, default: []
    field :rating, :float
    field :air_date, :date
    field :network, :string
    field :imdb_id, :string
    field :tmdb_id, :string
    field :tvdb_id, :string
    field :collection_id, :string
    field :collection_name, :string
    field :content_rating, :string
    field :original_title, :string
    field :status, Ecto.Enum, values: [:continuing, :ended, :upcoming]
    field :trailer_url, :string
    embeds_many :ratings, Rating
    embeds_many :people, Person, load_in_query: false
    field :images, :map, default: %{}
    field :sources, {:array, :string}, default: []
    field :asked, {:array, :string}, default: []
    field :fetched_at, :utc_datetime
  end
end

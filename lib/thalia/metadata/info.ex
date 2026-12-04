defmodule Thalia.Metadata.Info do
  @moduledoc """
  What one provider knows about an item. May be incomplete

    * `content_rating` - the certification, e.g. "PG-13" or "TV-MA"
    * `original_title` - the title in its original language
    * `status` - a show's: still airing, ended, or not aired yet
    * `trailer_url` - a YouTube link
    * `ratings` - every site's score (`Thalia.Metadata.Rating`); `rating` is the one shown
    * `people` - cast and crew (`Thalia.Metadata.Person`)
  """
  alias Thalia.Metadata.{Person, Rating}

  @type status :: :continuing | :ended | :upcoming

  @type t :: %__MODULE__{
          title: String.t() | nil,
          overview: String.t() | nil,
          genres: [String.t()],
          rating: float() | nil,
          air_date: Date.t() | nil,
          network: String.t() | nil,
          content_rating: String.t() | nil,
          original_title: String.t() | nil,
          status: status() | nil,
          trailer_url: String.t() | nil,
          ratings: [Rating.t()],
          people: [Person.t()],
          ids: %{String.t() => String.t()},
          images: %{String.t() => String.t()}
        }

  defstruct title: nil,
            overview: nil,
            genres: [],
            rating: nil,
            air_date: nil,
            network: nil,
            content_rating: nil,
            original_title: nil,
            status: nil,
            trailer_url: nil,
            ratings: [],
            people: [],
            ids: %{},
            images: %{}

  @doc "This, with every empty field taken from `other`: earlier providers win."
  @spec fill(t(), t()) :: t()
  def fill(info, other) do
    %__MODULE__{
      title: text(info.title, other.title),
      overview: text(info.overview, other.overview),
      genres: if(info.genres == [], do: other.genres, else: info.genres),
      rating: info.rating || other.rating,
      air_date: info.air_date || other.air_date,
      network: text(info.network, other.network),
      content_rating: text(info.content_rating, other.content_rating),
      original_title: text(info.original_title, other.original_title),
      status: info.status || other.status,
      trailer_url: text(info.trailer_url, other.trailer_url),
      ratings: if(info.ratings == [], do: other.ratings, else: info.ratings),
      people: if(info.people == [], do: other.people, else: info.people),
      ids: Map.merge(other.ids, info.ids),
      images: Map.merge(other.images, info.images)
    }
  end

  defp text(mine, theirs), do: if(blank?(mine), do: theirs, else: mine)

  defp blank?(nil), do: true
  defp blank?(text), do: String.trim(text) == ""

  @doc "True when no field holds anything: the provider knew nothing."
  @spec empty?(t()) :: boolean()
  def empty?(info) do
    Enum.all?(
      [info.title, info.overview, info.network, info.content_rating, info.original_title] ++
        [info.trailer_url],
      &blank?/1
    ) and info.genres == [] and is_nil(info.rating) and is_nil(info.air_date) and
      is_nil(info.status) and info.ratings == [] and info.people == [] and info.ids == %{} and
      info.images == %{}
  end
end

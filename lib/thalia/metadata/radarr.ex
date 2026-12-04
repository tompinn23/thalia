defmodule Thalia.Metadata.Radarr do
  @moduledoc """
  A Radarr: what it already fetched for the movies it manages. `load/1` lists every movie
  once per refresh; each matched movie then asks for its cast and crew. A movie of a
  franchise also gets its TMDB collection's id and name in `ids`, under `"collection"` and
  `"collection-name"`.
  """

  alias Thalia.Metadata.{Arr, Info, Person, Rating}

  @behaviour Thalia.Metadata.Provider

  @typedoc "A movie as indexed by `load/1`: Radarr's id for it, and what it knows."
  @type movie :: %{id: integer(), info: Info.t()}

  # First of cinema, combined (Radarr 5), digital and physical release
  @release_fields ["inCinemas", "releaseDate", "digitalRelease", "physicalRelease"]

  @rating_sources %{
    "imdb" => :imdb,
    "tmdb" => :tmdb,
    "trakt" => :trakt,
    "metacritic" => :metacritic,
    "rottenTomatoes" => :rotten_tomatoes
  }

  # The crew kept, by job; every job in the Writing department is a writer.
  @crew_jobs %{
    "Director" => :director,
    "Producer" => :producer,
    "Executive Producer" => :producer,
    "Original Music Composer" => :composer
  }

  @impl true
  def name(), do: "radarr"

  @impl true
  def load(config) do
    with {:ok, all} <- Arr.get(config, "/movie") do
      {:ok, Map.put(config, :index, Arr.index(all, &movie/1))}
    end
  end

  @impl true
  def show(_config, _show), do: {:ok, %Info{}}

  @impl true
  def season(_config, _show, _season_ref), do: {:ok, %{season: %Info{}, episodes: %{}}}

  @impl true
  def movie(config, movie) do
    case Arr.find(config.index, movie) do
      nil ->
        {:ok, %Info{}}

      found ->
        with {:ok, credits} <- Arr.get(config, "/credit", movieId: found.id) do
          {:ok, %{found.info | people: people(credits)}}
        end
    end
  end

  @spec movie(map()) :: movie()
  defp movie(%{"id" => id} = movie) when is_integer(id) do
    %{
      id: id,
      info: %Info{
        title: Arr.text(movie, "title"),
        overview: Arr.text(movie, "overview"),
        genres: Arr.names(movie["genres"]),
        rating: rating(movie["ratings"] || %{}),
        air_date: Enum.find_value(@release_fields, &Arr.date(movie[&1])),
        network: Arr.text(movie, "studio"),
        content_rating: Arr.text(movie, "certification"),
        original_title: Arr.text(movie, "originalTitle"),
        trailer_url: trailer_url(Arr.text(movie, "youTubeTrailerId")),
        ratings: ratings(movie["ratings"] || %{}),
        ids: Map.merge(Arr.ids(movie), collection(movie["collection"])),
        images: Arr.images(movie["images"])
      }
    }
  end

  defp collection(nil), do: %{}

  defp collection(collection) do
    name = Arr.text(collection, "title") || Arr.text(collection, "name")

    case Arr.ids(collection) do
      %{"tmdb" => id} when name != nil -> %{"collection" => id, "collection-name" => name}
      _ -> %{}
    end
  end

  # Radarr 4+: {"tmdb": {"value": 7.8, "votes": ..}, "imdb": {..}}; Radarr 3: {"value": ..}
  defp rating(ratings) do
    Arr.rating(ratings["tmdb"]) || Arr.rating(ratings["imdb"]) || Arr.rating(ratings)
  end

  # Every named site that scored it, in a fixed order. Metacritic and Rotten Tomatoes
  # always say 0 votes: their scores are critics', not counted votes.
  @spec ratings(map()) :: [Rating.t()]
  defp ratings(ratings) do
    for {key, source} <- Enum.sort_by(@rating_sources, &elem(&1, 1)),
        %{"value" => value} = rating <- [ratings[key]],
        is_number(value) and value > 0 do
      votes = rating["votes"]

      %Rating{
        source: source,
        value: value * 1.0,
        votes: if(votes in [nil, 0], do: nil, else: votes)
      }
    end
  end

  defp trailer_url(nil), do: nil
  defp trailer_url(youtube_id), do: "https://www.youtube.com/watch?v=" <> youtube_id

  # Radarr's GET /credit: the cast in billing order, then the crew we keep, as listed
  @spec people([map()]) :: [Person.t()]
  defp people(credits) do
    {cast, crew} = Enum.split_with(credits, &(&1["type"] == "cast"))

    actors =
      cast
      |> Enum.sort_by(& &1["order"])
      |> Enum.map(&person(&1, :actor, Arr.text(&1, "character")))

    kept =
      for credit <- crew,
          kind = crew_kind(credit),
          do: person(credit, kind, Arr.text(credit, "job"))

    (actors ++ kept)
    |> Enum.reject(&is_nil(&1.name))
    |> Enum.uniq_by(&{&1.name, &1.kind, &1.role})
  end

  # Its public URL, as `Arr.images/1` picks item artwork
  defp headshot(images) do
    Enum.find_value(images, fn
      %{"coverType" => "headshot", "remoteUrl" => "http" <> _ = url} -> url
      _ -> nil
    end)
  end

  defp crew_kind(%{"department" => "Writing"}), do: :writer
  defp crew_kind(credit), do: @crew_jobs[credit["job"]]

  defp person(credit, kind, role) do
    %Person{
      name: Arr.text(credit, "personName"),
      kind: kind,
      role: role,
      image: headshot(credit["images"] || []),
      tmdb_id: Map.get(Arr.ids(%{"tmdbId" => credit["personTmdbId"]}), "tmdb")
    }
  end
end

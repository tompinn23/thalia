defmodule Thalia.Metadata.Radarr do
  @moduledoc """
  A Radarr: what it already fetched for the movies it manages. `load/1` lists every movie
  once per refresh. A movie of a franchise also gets its TMDB collection's id and name in
  `ids`, under `"collection"` and `"collection-name"`.
  """

  alias Thalia.Metadata.{Arr, Info}

  @behaviour Thalia.Metadata.Provider

  # First of cinema, combined (Radarr 5), digital and physical release
  @release_fields ["inCinemas", "releaseDate", "digitalRelease", "physicalRelease"]

  @impl true
  def name(), do: "radarr"

  @impl true
  def load(config) do
    with {:ok, all} <- Arr.get(config, "/movie") do
      {:ok, Map.put(config, :index, Arr.index(all, &movie_info/1))}
    end
  end

  @impl true
  def show(_config, _show), do: {:ok, %Info{}}

  @impl true
  def season(_config, _show, _season_ref), do: {:ok, %{season: %Info{}, episodes: %{}}}

  @impl true
  def movie(config, movie) do
    {:ok, Arr.find(config.index, movie) || %Info{}}
  end

  @spec movie_info(map()) :: Info.t()
  defp movie_info(movie) do
    %Info{
      title: Arr.text(movie, "title"),
      overview: Arr.text(movie, "overview"),
      genres: Arr.names(movie["genres"]),
      rating: rating(movie["ratings"] || %{}),
      air_date: Enum.find_value(@release_fields, &Arr.date(movie[&1])),
      network: Arr.text(movie, "studio"),
      ids: Map.merge(Arr.ids(movie), collection(movie["collection"])),
      images: Arr.images(movie["images"])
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
end

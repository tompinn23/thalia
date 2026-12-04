defmodule Thalia.Metadata.Sonarr do
  @moduledoc """
  A Sonarr: what it already fetched for the shows it manages, numbered exactly as its files
  are named. `load/1` lists every series once per refresh; each season then asks for its
  own episodes.
  """

  alias Thalia.Metadata.{Arr, Info}

  @behaviour Thalia.Metadata.Provider

  # Sonarr's series status; "deleted" (gone from TVDB) says nothing about airing
  @statuses %{"continuing" => :continuing, "ended" => :ended, "upcoming" => :upcoming}

  @typedoc "A series as indexed by `load/1`: Sonarr's id for it, and what it knows."
  @type series :: %{
          id: integer(),
          info: Info.t(),
          season_images: %{non_neg_integer() => %{String.t() => String.t()}}
        }

  @impl true
  def name(), do: "sonarr"

  @impl true
  def load(config) do
    with {:ok, all} <- Arr.get(config, "/series") do
      {:ok, Map.put(config, :index, Arr.index(all, &series/1))}
    end
  end

  @impl true
  def show(config, show) do
    case Arr.find(config.index, show) do
      nil -> {:ok, %Info{}}
      series -> {:ok, series.info}
    end
  end

  @impl true
  def season(config, show, season_ref) do
    case Arr.find(config.index, show) do
      nil ->
        {:ok, %{season: %Info{}, episodes: %{}}}

      series ->
        params = [seriesId: series.id, seasonNumber: season_ref.number, includeImages: true]

        with {:ok, all} <- Arr.get(config, "/episode", params) do
          {:ok,
           %{
             season: %Info{images: Map.get(series.season_images, season_ref.number, %{})},
             episodes: Map.new(all, &{&1["episodeNumber"], episode(&1)})
           }}
        end
    end
  end

  @impl true
  def movie(_config, _movie), do: {:ok, %Info{}}

  @spec series(map()) :: series()
  defp series(%{"id" => id} = series) when is_integer(id) do
    %{
      id: id,
      info: %Info{
        title: Arr.text(series, "title"),
        overview: Arr.text(series, "overview"),
        genres: Arr.names(series["genres"]),
        rating: Arr.rating(series["ratings"]),
        air_date: Arr.date(series["firstAired"]),
        network: Arr.text(series, "network"),
        content_rating: Arr.text(series, "certification"),
        status: @statuses[series["status"]],
        ids: Arr.ids(series),
        images: Arr.images(series["images"])
      },
      season_images:
        Map.new(series["seasons"] || [], &{&1["seasonNumber"], Arr.images(&1["images"])})
    }
  end

  defp episode(episode) do
    %Info{
      title: episode |> Arr.text("title") |> named(),
      overview: Arr.text(episode, "overview"),
      rating: Arr.rating(episode["ratings"]),
      air_date: Arr.date(episode["airDate"]),
      images: Arr.images(episode["images"])
    }
  end

  # "TBA" is Sonarr's placeholder until the episode is named
  defp named(nil), do: nil
  defp named(title), do: if(String.upcase(title) == "TBA", do: nil, else: title)
end

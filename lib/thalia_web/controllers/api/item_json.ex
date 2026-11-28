defmodule ThaliaWeb.API.ItemJSON do
  @moduledoc """
  Renders `Thalia.Media.Item` as calliope's `Item` and `ItemPage` schemas
  (priv/openapi.yaml). This module is the one place that knows the wire
  format for items: camelCase keys, epoch-ms times, every required key present
  even when null.

  The pattern for every other resource is the same: a `*JSON` module with a
  `data/1` for one struct and a function per controller action.
  """

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Media.Item
  alias ThaliaWeb.API.WatchStateJSON

  @doc "`GET /api/v1/libraries/:libraryId/items`: an `ItemPage`."
  def index(%{page: page}) do
    %{
      items: Enum.map(page.items, &data/1),
      total: page.total,
      limit: page.limit,
      offset: page.offset
    }
  end

  @doc "One `Item`."
  def data(%Item{} = item) do
    %{
      id: item.id,
      libraryId: item.library_id,
      parentId: item.parent_id,
      type: enum(item.type),
      title: item.title,
      sortTitle: item.sort_title,
      year: item.year,
      seasonNumber: item.season_number,
      episodeNumber: item.episode_number,
      imdbId: item.imdb_id,
      tmdbId: item.tmdb_id,
      tvdbId: item.tvdb_id,
      addedAt: datetime(item.added_at),
      updatedAt: datetime(item.updated_at),
      contentUpdatedAt: datetime(item.content_updated_at),
      childCount: item.child_count,
      episodeCount: item.episode_count,
      durationMs: item.duration_ms,
      images: item.images |> Enum.map(&enum/1) |> Enum.sort(),
      overview: item.overview,
      genres: item.genres,
      rating: item.rating,
      airDate: date(item.air_date),
      network: item.network,
      watch: WatchStateJSON.data(item.watch)
    }
  end
end

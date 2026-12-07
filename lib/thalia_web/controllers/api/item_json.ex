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

  @doc "An `ItemPage`: a library's items, an item's children or episodes, search, continue, history."
  def index(%{page: page}) do
    %{
      items: Enum.map(page.items, &data/1),
      total: page.total,
      limit: page.limit,
      offset: page.offset
    }
  end

  @doc "One `Item`, as the watch endpoints answer."
  def show(%{item: item}), do: data(item)

  @doc """
  An `ItemDetail`: the item, the items above it, its cast and crew, and for a show or season
  what to play.
  """
  def detail(%{detail: detail}) do
    detail.item
    |> data()
    |> Map.merge(%{
      ancestors:
        Enum.map(detail.ancestors, fn ancestor ->
          %{
            id: ancestor.id,
            type: enum(ancestor.type),
            title: ancestor.title,
            seasonNumber: ancestor.season_number
          }
        end),
      people: Enum.map(detail.people, &person/1),
      nextUp: detail.next_up && data(detail.next_up)
    })
  end

  @doc """
  A `Book`: an audiobook, its parts in playing order (where each starts on the book's
  timeline) and its chapters on that timeline.
  """
  def book(%{book: book}) do
    %{
      item: data(book.item),
      parts:
        Enum.map(book.parts, fn part ->
          %{
            index: part.index,
            fileId: part.file.id,
            title: part.title,
            startMs: part.start_ms,
            durationMs: part.duration_ms,
            mimeType: Thalia.Audiobooks.mime_type(part.file)
          }
        end),
      chapters:
        Enum.map(book.chapters, fn chapter ->
          %{
            index: chapter.index,
            title: chapter.title,
            startMs: chapter.start_ms,
            endMs: chapter.end_ms,
            part: chapter.part
          }
        end)
    }
  end

  # A `Person`; its headshot is at its position in `people` (getPersonImage)
  defp person(person) do
    %{
      name: person.name,
      kind: enum(person.kind),
      role: person.role,
      tmdbId: person.tmdb_id,
      hasImage: person.image != nil
    }
  end

  # A `Rating`
  defp rating(rating) do
    %{
      source: rating.source |> enum() |> Phoenix.Naming.camelize(:lower),
      value: rating.value,
      votes: rating.votes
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
      author: item.author,
      narrator: item.narrator,
      series: item.series,
      seriesPosition: item.series_position,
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
      contentRating: item.content_rating,
      originalTitle: item.original_title,
      status: enum(item.status),
      trailerUrl: item.trailer_url,
      ratings: Enum.map(item.ratings, &rating/1),
      watch: WatchStateJSON.data(item.watch)
    }
  end
end

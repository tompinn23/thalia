defmodule Thalia.Media.ItemQuery do
  @moduledoc """
  Loads items with what isn't stored on their row: how many children and episodes they
  have, how long they play, what the metadata providers know about them
  (`Thalia.Metadata.ItemMetadata`), and one user's `Thalia.Media.WatchState` (for shows
  and seasons, rolled up from their episodes).

  Build a query from `items/1` (bindings `:item`, `:metadata` and `:watch`), add `where`/`order_by`,
  and load it with `all/2` or `one/2`. `watched/1` filters by the same played rule the
  watch state uses.
  """

  import Ecto.Query

  alias Thalia.Media.{Item, WatchState}
  alias Thalia.Metadata.ItemMetadata
  alias Thalia.Repo

  @doc """
  Every item, with its metadata joined as `:metadata` and `user_id`'s watch row as
  `:watch` (nil where there is none).
  """
  @spec items(integer()) :: Ecto.Query.t()
  def items(user_id) do
    from(i in Item,
      as: :item,
      left_join: m in ItemMetadata,
      as: :metadata,
      on: m.item_id == i.id,
      left_join: w in "watch_states",
      as: :watch,
      on: w.item_id == i.id and w.user_id == ^user_id
    )
  end

  @doc "Loads the query's items with their counts and `user_id`'s watch state."
  @spec all(Ecto.Query.t(), integer()) :: [Item.t()]
  def all(query, user_id) do
    query
    |> select(^Map.put(extras(user_id), :item, dynamic([item: i], i)))
    |> Repo.all()
    |> Enum.map(&load/1)
  end

  @doc "Like `all/2`, for at most one item; nil when there's none."
  @spec one(Ecto.Query.t(), integer()) :: Item.t() | nil
  def one(query, user_id) do
    case all(limit(query, 1), user_id) do
      [item] -> item
      [] -> nil
    end
  end

  @doc """
  True for played movies and episodes, and for shows and seasons whose episodes are all
  played. Use in `where`, or negated for unplayed.
  """
  @spec watched(integer()) :: Ecto.Query.dynamic_expr()
  def watched(user_id) do
    dynamic(
      [item: i, watch: w],
      fragment(
        "CASE WHEN ? IN ('show', 'season') THEN ? > 0 AND ? = ? ELSE coalesce(?, 0) END",
        i.type,
        ^episode_count(),
        ^episodes_played(user_id),
        ^episode_count(),
        w.played
      )
    )
  end

  @spec extras(integer()) :: %{atom() => Ecto.Query.dynamic_expr()}
  defp extras(user_id) do
    %{
      metadata: dynamic([metadata: m], m),
      child_count:
        dynamic(
          [item: i],
          fragment("(SELECT count(*) FROM items c WHERE c.parent_id = ?)", i.id)
        ),
      episode_count: episode_count(),
      # A movie's files are versions of it; an audiobook's are its parts, one after another.
      duration_ms:
        dynamic(
          [item: i],
          fragment(
            """
            (SELECT CASE ? WHEN 'audiobook' THEN sum(f.duration_ms) ELSE max(f.duration_ms) END
             FROM item_files l JOIN media_files f ON f.id = l.file_id WHERE l.item_id = ?)
            """,
            i.type,
            i.id
          )
        ),
      position_ms: dynamic([watch: w], coalesce(w.position_ms, 0)),
      played: dynamic([watch: w], type(coalesce(w.played, false), :boolean)),
      play_count: dynamic([watch: w], coalesce(w.play_count, 0)),
      last_played_at: dynamic([watch: w], type(w.last_played_at, :utc_datetime)),
      episodes_played: episodes_played(user_id),
      episodes_play_count:
        dynamic(
          [item: i],
          fragment(
            """
            (SELECT coalesce(sum(ws.play_count), 0) FROM items e
             JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?
             WHERE e.type = 'episode'
               AND (e.parent_id = ? OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = ?)))
            """,
            ^user_id,
            i.id,
            i.id
          )
        ),
      episodes_last_played_at:
        dynamic(
          [item: i],
          type(
            fragment(
              """
              (SELECT max(ws.last_played_at) FROM items e
               JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?
               WHERE e.type = 'episode'
                 AND (e.parent_id = ? OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = ?)))
              """,
              ^user_id,
              i.id,
              i.id
            ),
            :utc_datetime
          )
        )
    }
  end

  # A show's episodes (through its seasons) or a season's; nil for movies and episodes.
  @spec episode_count() :: Ecto.Query.dynamic_expr()
  defp episode_count do
    dynamic(
      [item: i],
      fragment(
        """
        CASE ?
          WHEN 'show' THEN (SELECT count(*) FROM items s JOIN items e ON e.parent_id = s.id WHERE s.parent_id = ?)
          WHEN 'season' THEN (SELECT count(*) FROM items e WHERE e.parent_id = ?)
        END
        """,
        i.type,
        i.id,
        i.id
      )
    )
  end

  @spec episodes_played(integer()) :: Ecto.Query.dynamic_expr()
  defp episodes_played(user_id) do
    dynamic(
      [item: i],
      fragment(
        """
        (SELECT count(*) FROM items e
         JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ? AND ws.played
         WHERE e.type = 'episode'
           AND (e.parent_id = ? OR e.parent_id IN (SELECT s.id FROM items s WHERE s.parent_id = ?)))
        """,
        ^user_id,
        i.id,
        i.id
      )
    )
  end

  @spec load(%{item: Item.t()}) :: Item.t()
  defp load(%{item: item} = x) do
    %{
      item
      | child_count: x.child_count,
        episode_count: x.episode_count,
        duration_ms: x.duration_ms,
        watch: watch_state(item.type, x)
    }
    |> with_metadata(x.metadata)
  end

  # The providers' title wins over the one from the file name; ids found from the names
  # stay, and the providers' fill the gaps. Their artwork kinds are served by
  # ThaliaWeb.ImageController.
  @spec with_metadata(Item.t(), ItemMetadata.t() | nil) :: Item.t()
  defp with_metadata(item, nil), do: item

  defp with_metadata(item, metadata) do
    %{
      item
      | title: metadata.title || item.title,
        year: item.year || (metadata.air_date && metadata.air_date.year),
        imdb_id: item.imdb_id || metadata.imdb_id,
        tmdb_id: item.tmdb_id || metadata.tmdb_id,
        tvdb_id: item.tvdb_id || metadata.tvdb_id,
        overview: metadata.overview,
        genres: metadata.genres,
        rating: metadata.rating,
        air_date: metadata.air_date,
        network: metadata.network,
        content_rating: metadata.content_rating,
        original_title: metadata.original_title,
        status: metadata.status,
        trailer_url: metadata.trailer_url,
        ratings: metadata.ratings,
        images: metadata.images |> Map.keys() |> Enum.flat_map(&image_kind/1) |> Enum.sort()
    }
  end

  @image_kinds %{
    "backdrop" => :backdrop,
    "banner" => :banner,
    "logo" => :logo,
    "poster" => :poster,
    "thumb" => :thumb
  }

  defp image_kind(kind) do
    case @image_kinds do
      %{^kind => atom} -> [atom]
      _ -> []
    end
  end

  @spec watch_state(Item.item_type(), map()) :: WatchState.t()
  defp watch_state(type, x) when type in [:show, :season] do
    %WatchState{
      position_ms: 0,
      played: x.episode_count > 0 and x.episodes_played == x.episode_count,
      play_count: x.episodes_play_count,
      last_played_at: x.episodes_last_played_at,
      unplayed_count: x.episode_count - x.episodes_played
    }
  end

  defp watch_state(_type, x) do
    %WatchState{
      position_ms: x.position_ms,
      played: x.played,
      play_count: x.play_count,
      last_played_at: x.last_played_at,
      unplayed_count: nil
    }
  end
end

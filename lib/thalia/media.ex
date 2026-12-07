defmodule Thalia.Media do
  @moduledoc """
  Libraries, the items in them, and each user's watch progress: what the
  browsing pages (home, library, movie, show, search, watch) read from, and
  later what the `/api/v1/libraries`, `/items` and `/search` endpoints use.

  Everything takes the caller's `Thalia.Accounts.Scope` first, so results can
  be per user (watch progress; which libraries they may see isn't modelled yet).
  Items come with their counts and the caller's watch state (see
  `Thalia.Media.ItemQuery`).

  Results are domain structs (snake_case, atoms, `DateTime`s). The JSON API
  renders them in calliope's wire format in `ThaliaWeb.API.*JSON`.
  """

  import Ecto.Query

  alias Thalia.Repo
  alias Thalia.Accounts.Scope

  alias Thalia.Media.{
    Item,
    ItemQuery,
    Library,
    Device,
    MediaFile,
    MediaStream,
    Playback,
    PlaybackRequest,
    SubtitleTrack,
    SubtitleFile
  }

  alias Thalia.Metadata.ItemMetadata
  alias Thalia.Playback.{Decider, Decision}
  alias Thalia.Preferences
  alias Thalia.Scanner.SortTitles
  alias Thalia.{MediaTokens, NowPlaying, Probe, Subtitles, Transcode}

  require Logger

  @typedoc "A movie or episode, with the season and show an episode belongs to."
  @type watch_entry :: %{item: Item.t(), season: Item.t() | nil, show: Item.t() | nil}

  @typedoc "One row of the home page: a library's newest additions."
  @type library_row :: %{library: Library.t(), recent: [Item.t()], total: non_neg_integer()}

  @typedoc """
  One slide of the home page banner. `:continue` slides are something being
  watched, `:new` slides are recent additions. Slides need a backdrop image.
  """
  @type hero_slide :: %{
          kind: :continue | :new,
          entry: watch_entry(),
          library_name: String.t() | nil
        }

  @typedoc "The home page. Built from several API calls; it isn't an API schema itself."
  @type dashboard :: %{
          hero: [hero_slide()],
          rows: [library_row()],
          continue_watching: [watch_entry()]
        }

  @typedoc "A page of items: the API's `ItemPage`. `total` counts every match, not just this page."
  @type item_page :: %{
          items: [Item.t()],
          total: non_neg_integer(),
          limit: pos_integer(),
          offset: non_neg_integer()
        }

  @typedoc """
  An audiobook with its parts in playing order and its chapters on the book's timeline (see
  `Thalia.Audiobooks`).
  """
  @type book :: %{
          item: Item.t(),
          parts: [Thalia.Audiobooks.part()],
          chapters: [Thalia.Audiobooks.chapter()]
        }

  @typedoc "Everything the movie and watch pages need."
  @type watch_info :: %{
          item: Item.t(),
          season: Item.t() | nil,
          show: Item.t() | nil,
          files: [MediaFile.t()]
        }

  @typedoc """
  A show page. `seasons` lists numbered seasons in order then specials;
  `season` is the one on screen; `up_next` is what the big Play button plays
  (the API's `ItemDetail.nextUp`).
  """
  @type show_page :: %{
          show: Item.t(),
          seasons: [Item.t()],
          season: Item.t() | nil,
          episodes: [Item.t()],
          up_next: %{episode: Item.t(), season: Item.t()} | nil
        }

  ## Libraries

  @doc "The libraries the user can browse, by name, with their roots."
  @spec list_libraries(Scope.t()) :: [Library.t()]
  def list_libraries(%Scope{} = _scope),
    do: from(l in Library, order_by: [l.name, l.id], preload: :roots) |> Repo.all()

  @doc "A library by id, with its roots, or nil."
  @spec get_library(Scope.t(), integer()) :: Library.t() | nil
  def get_library(%Scope{} = _scope, library_id),
    do: Library |> Repo.get(library_id) |> Repo.preload(:roots)

  @doc "A media file by id, or nil."
  @spec get_file(Scope.t(), integer()) :: MediaFile.t() | nil
  def get_file(%Scope{} = _scope, file_id), do: Repo.get(MediaFile, file_id)

  @doc """
  A page of a library's top-level items (shows and movies), filtered and
  sorted before paging.

  ## Options

    * `:offset` - how many to skip (default 0)
    * `:limit` - page size, 1..500 (default 100)
    * `:sort` - `:title` (default), `:title_desc`, `:recent`, `:year_desc`
    * `:watch` - `:all` (default), `:watched`, `:unwatched`; a show is watched
      only when all its episodes are
    * `:genre` - an exact genre name, ignoring case
    * `:year` - a release year

  `:recent` orders by when the newest file was written. Nothing stores genres until
  metadata is scraped, so any `:genre` matches nothing.
  """
  @spec list_library_items(Scope.t(), integer(), keyword()) :: item_page()
  def list_library_items(%Scope{} = scope, library_id, opts \\ []) do
    user_id = scope.user.id

    ItemQuery.items(user_id)
    |> where([item: i], i.library_id == ^library_id and is_nil(i.parent_id))
    |> filter_year(Keyword.get(opts, :year))
    |> filter_genre(Keyword.get(opts, :genre))
    |> filter_watch(Keyword.get(opts, :watch, :all), user_id)
    |> page(sort(Keyword.get(opts, :sort, :title)), user_id, opts)
  end

  @spec filter_year(Ecto.Query.t(), integer() | nil) :: Ecto.Query.t()
  defp filter_year(query, nil), do: query
  defp filter_year(query, year), do: where(query, [item: i], i.year == ^year)

  # No item has genres until metadata is scraped.
  @spec filter_genre(Ecto.Query.t(), String.t() | nil) :: Ecto.Query.t()
  defp filter_genre(query, nil), do: query
  defp filter_genre(query, _genre), do: where(query, false)

  @spec filter_watch(Ecto.Query.t(), :all | :watched | :unwatched, integer()) :: Ecto.Query.t()
  defp filter_watch(query, :all, _user_id), do: query
  defp filter_watch(query, :watched, user_id), do: where(query, ^ItemQuery.watched(user_id))

  defp filter_watch(query, :unwatched, user_id),
    do: where(query, ^dynamic(not (^ItemQuery.watched(user_id))))

  # Ties break on id, so pages never overlap or skip an item.
  @spec sort(:title | :title_desc | :recent | :year_desc) :: keyword()
  defp sort(:title), do: [asc: dynamic([item: i], i.sort_title), asc: dynamic([item: i], i.id)]

  defp sort(:title_desc),
    do: [desc: dynamic([item: i], i.sort_title), desc: dynamic([item: i], i.id)]

  defp sort(:recent),
    do: [
      desc: dynamic([item: i], i.content_updated_at),
      asc: dynamic([item: i], i.sort_title),
      asc: dynamic([item: i], i.id)
    ]

  defp sort(:year_desc),
    do: [
      desc_nulls_last: dynamic([item: i], i.year),
      asc: dynamic([item: i], i.sort_title),
      asc: dynamic([item: i], i.id)
    ]

  # One page of the query, sorted, with the count of everything it matches.
  @spec page(Ecto.Query.t(), keyword(), integer(), keyword()) :: item_page()
  defp page(query, order, user_id, opts) do
    limit = Keyword.get(opts, :limit, 100)
    offset = Keyword.get(opts, :offset, 0)

    items =
      query
      |> order_by(^order)
      |> limit(^limit)
      |> offset(^offset)
      |> ItemQuery.all(user_id)

    %{items: items, total: Repo.aggregate(query, :count), limit: limit, offset: offset}
  end

  ## Home

  @recent_per_library 20
  @hero_slides 5
  @continue_limit 20

  @doc "The home page: what's being watched, and each library's newest additions."
  @spec dashboard(Scope.t()) :: dashboard()
  def dashboard(%Scope{} = scope) do
    continue = continue_watching(scope.user.id)

    rows =
      from(l in Library, order_by: [l.name, l.id])
      |> Repo.all()
      |> Enum.map(fn library ->
        page = list_library_items(scope, library.id, sort: :recent, limit: @recent_per_library)
        %{library: library, recent: page.items, total: page.total}
      end)
      |> Enum.reject(&(&1.recent == []))

    names = Map.new(rows, &{&1.library.id, &1.library.name})

    continue_slides =
      for entry <- continue do
        %{kind: :continue, entry: entry, library_name: names[entry.item.library_id]}
      end

    new_slides =
      for row <- rows, item <- row.recent do
        %{
          kind: :new,
          entry: %{item: item, season: nil, show: nil},
          library_name: row.library.name
        }
      end

    hero =
      (continue_slides ++ new_slides)
      |> Enum.filter(&(:backdrop in (&1.entry.show || &1.entry.item).images))
      |> Enum.take(@hero_slides)

    %{hero: hero, rows: rows, continue_watching: continue}
  end

  # Movies stopped part-way through, and per show either the latest-played episode (if stopped
  # part-way, or left unfinished within a minute) or the next unplayed one after it (specials
  # aside); latest first.
  @continue_watching """
  WITH eps AS (
    SELECT e.id, s.parent_id AS show_id, s.season_number AS sn, e.episode_number AS en
    FROM items e JOIN items s ON s.id = e.parent_id
    WHERE e.type = 'episode' AND s.type = 'season'
  ),
  latest AS (
    SELECT eps.*, ws.played, ws.position_ms, ws.last_played_at,
           row_number() OVER (PARTITION BY eps.show_id
                              ORDER BY ws.last_played_at DESC, eps.sn DESC, eps.en DESC) AS rn
    FROM eps JOIN watch_states ws ON ws.item_id = eps.id AND ws.user_id = ?1
    WHERE ws.last_played_at IS NOT NULL
  ),
  resume AS (
    SELECT CASE
             WHEN l.position_ms > 0 OR NOT l.played THEN l.id
             WHEN l.played THEN (
               SELECT n.id FROM eps n
               LEFT JOIN watch_states nw ON nw.item_id = n.id AND nw.user_id = ?1
               WHERE n.show_id = l.show_id AND n.sn > 0 AND (n.sn, n.en) > (l.sn, l.en)
                 AND NOT coalesce(nw.played, 0)
               ORDER BY n.sn, n.en LIMIT 1)
           END AS item_id,
           l.last_played_at AS at
    FROM latest l WHERE l.rn = 1
  )
  SELECT item_id FROM (
    SELECT item_id, at FROM resume WHERE item_id IS NOT NULL
    UNION ALL
    SELECT ws.item_id, ws.last_played_at FROM watch_states ws
    WHERE ws.user_id = ?1 AND ws.position_ms > 0 AND ws.item_id NOT IN (SELECT id FROM eps)
  )
  ORDER BY at DESC, item_id
  LIMIT ?2
  """

  @spec continue_watching(integer()) :: [watch_entry()]
  defp continue_watching(user_id) do
    ids =
      Repo.query!(@continue_watching, [user_id, @continue_limit]).rows
      |> Enum.map(fn [id] -> id end)

    items =
      ItemQuery.items(user_id)
      |> where([item: i], i.id in ^ids)
      |> ItemQuery.all(user_id)
      |> Map.new(&{&1.id, &1})

    Enum.map(ids, &entry(Map.fetch!(items, &1), user_id))
  end

  # An item with the season and show above it (nil for movies).
  @spec entry(Item.t(), integer()) :: watch_entry()
  defp entry(%Item{type: :episode} = item, user_id) do
    season = get_item(item.parent_id, user_id)
    %{item: item, season: season, show: get_item(season.parent_id, user_id)}
  end

  defp entry(item, _user_id), do: %{item: item, season: nil, show: nil}

  @spec get_item(integer(), integer()) :: Item.t() | nil
  defp get_item(id, user_id),
    do: ItemQuery.items(user_id) |> where([item: i], i.id == ^id) |> ItemQuery.one(user_id)

  ## Items

  @doc "A movie, episode or audiobook with its parents and files, or nil."
  @spec get_watch_info(Scope.t(), integer()) :: watch_info() | nil
  def get_watch_info(%Scope{} = scope, item_id) do
    user_id = scope.user.id

    case get_item(item_id, user_id) do
      %Item{type: type} = item when type in [:movie, :episode, :audiobook] ->
        files =
          from(f in MediaFile,
            join: l in "item_files",
            on: l.file_id == f.id,
            where: l.item_id == ^item.id,
            order_by: [f.path, f.id]
          )
          |> Repo.all()

        item |> entry(user_id) |> Map.put(:files, files)

      _none_or_container ->
        nil
    end
  end

  @doc "An audiobook with its parts and chapters (see `t:book/0`), or nil."
  @spec get_book(Scope.t(), integer()) :: book() | nil
  def get_book(%Scope{} = scope, item_id) do
    case get_watch_info(scope, item_id) do
      %{item: %Item{type: :audiobook} = item, files: files} ->
        parts = Thalia.Audiobooks.parts(files)
        %{item: item, parts: parts, chapters: Thalia.Audiobooks.chapters(parts)}

      _none_or_video ->
        nil
    end
  end

  @doc """
  A show with its seasons and one season's episodes, or nil.

  `item_id` may be the show or one of its seasons. `season_id` picks the
  season to show; nil means wherever the viewer is up to.
  """
  @spec get_show_page(Scope.t(), integer(), integer() | nil) :: show_page() | nil
  def get_show_page(%Scope{} = scope, item_id, season_id) do
    user_id = scope.user.id

    {show, opened_season_id} =
      case get_item(item_id, user_id) do
        %Item{type: :show} = show -> {show, nil}
        %Item{type: :season} = season -> {get_item(season.parent_id, user_id), season.id}
        _none_or_playable -> {nil, nil}
      end

    if show, do: show_page(show, season_id || opened_season_id, user_id)
  end

  @spec show_page(Item.t(), integer() | nil, integer()) :: show_page()
  defp show_page(show, wanted_season_id, user_id) do
    seasons =
      ItemQuery.items(user_id)
      |> where([item: i], i.parent_id == ^show.id)
      |> order_by([item: i], asc: i.season_number == 0, asc: i.season_number, asc: i.id)
      |> ItemQuery.all(user_id)

    up_next =
      case next_up(show, user_id) do
        nil -> nil
        episode -> %{episode: episode, season: Enum.find(seasons, &(&1.id == episode.parent_id))}
      end

    wanted = wanted_season_id || (up_next && up_next.season.id)
    season = Enum.find(seasons, List.first(seasons), &(&1.id == wanted))

    episodes =
      case season do
        nil ->
          []

        season ->
          ItemQuery.items(user_id)
          |> where([item: i], i.parent_id == ^season.id)
          |> order_by([item: i], asc: i.episode_number, asc: i.sort_title, asc: i.id)
          |> ItemQuery.all(user_id)
      end

    %{show: show, seasons: seasons, season: season, episodes: episodes, up_next: up_next}
  end

  # Where a show or season (?1) is picked up: the latest episode played, when it's stopped
  # part-way through or wasn't finished (left within a minute, so there's no position to resume
  # at), else the first unplayed one after it, else the first unplayed one. Episodes of
  # seasons numbered below ?3 aside: 1 leaves specials out, except for the specials season itself.
  @next_up """
  WITH eps AS (
    SELECT e.id, s.season_number AS sn, e.episode_number AS en,
           coalesce(ws.played, 0) AS played, coalesce(ws.position_ms, 0) AS position_ms,
           ws.last_played_at
    FROM items e JOIN items s ON s.id = e.parent_id
    LEFT JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?2
    WHERE e.type = 'episode' AND (s.parent_id = ?1 OR s.id = ?1)
  ),
  latest AS (
    SELECT * FROM eps WHERE last_played_at IS NOT NULL
    ORDER BY last_played_at DESC, sn DESC, en DESC LIMIT 1
  )
  SELECT coalesce(
    (SELECT id FROM latest WHERE position_ms > 0 OR NOT played),
    (SELECT n.id FROM eps n, latest l
     WHERE l.played AND NOT n.played AND n.sn >= ?3 AND (n.sn, n.en) > (l.sn, l.en)
     ORDER BY n.sn, n.en LIMIT 1),
    (SELECT n.id FROM eps n WHERE NOT n.played AND n.sn >= ?3 ORDER BY n.sn, n.en LIMIT 1)
  )
  """

  @spec next_up(Item.t(), integer()) :: Item.t() | nil
  defp next_up(%Item{} = show_or_season, user_id) do
    min_season = if show_or_season.season_number == 0, do: 0, else: 1

    case Repo.query!(@next_up, [show_or_season.id, user_id, min_season]).rows do
      [[nil]] -> nil
      [[id]] -> get_item(id, user_id)
    end
  end

  @doc """
  An item with the items above it, outermost first (an episode's show, then its season), its
  cast and crew, and for a show or season the episode to play (see the next-up rules on
  `get_show_page/3`); nil when there's no such item.
  """
  @spec get_item_detail(Scope.t(), integer()) ::
          %{
            item: Item.t(),
            ancestors: [Item.t()],
            people: [Thalia.Metadata.Person.t()],
            next_up: Item.t() | nil
          }
          | nil
  def get_item_detail(%Scope{} = scope, item_id) do
    user_id = scope.user.id

    with %Item{} = item <- get_item(item_id, user_id) do
      next_up = if item.type in [:show, :season], do: next_up(item, user_id)

      %{
        item: item,
        ancestors: ancestors(item),
        people: Thalia.Metadata.people(item.id),
        next_up: next_up
      }
    end
  end

  defp ancestors(%Item{parent_id: nil}), do: []

  defp ancestors(%Item{parent_id: parent_id}) do
    parent = Repo.get!(Item, parent_id)
    ancestors(parent) ++ [parent]
  end

  @doc """
  A page of a show's seasons or a season's episodes, in number order (specials first).
  `{:error, :not_found}` for no such item. Options as `search/3`.
  """
  @spec list_children(Scope.t(), integer(), keyword()) ::
          {:ok, item_page()} | {:error, :not_found}
  def list_children(%Scope{} = scope, item_id, opts \\ []) do
    user_id = scope.user.id

    with %Item{} = item <- get_item(item_id, user_id) || {:error, :not_found} do
      order = [
        asc: dynamic([item: i], i.season_number),
        asc: dynamic([item: i], i.episode_number),
        asc: dynamic([item: i], i.sort_title),
        asc: dynamic([item: i], i.id)
      ]

      {:ok,
       ItemQuery.items(user_id)
       |> where([item: i], i.parent_id == ^item.id)
       |> page(order, user_id, opts)}
    end
  end

  @doc """
  A page of every episode of a show or season, flat, in season then episode order (specials
  first). `{:error, :not_found}` for no such item, `{:error, :no_episodes}` for a movie or
  an episode. Options as `search/3`.
  """
  @spec list_episodes(Scope.t(), integer(), keyword()) ::
          {:ok, item_page()} | {:error, :not_found | :no_episodes}
  def list_episodes(%Scope{} = scope, item_id, opts \\ []) do
    user_id = scope.user.id

    case get_item(item_id, user_id) do
      %Item{type: type} = item when type in [:show, :season] ->
        order = [
          asc: dynamic([season: s], s.season_number),
          asc: dynamic([item: i], i.episode_number),
          asc: dynamic([item: i], i.id)
        ]

        {:ok,
         ItemQuery.items(user_id)
         |> join(:inner, [item: i], s in Item, as: :season, on: s.id == i.parent_id)
         |> where(
           [item: i, season: s],
           i.type == :episode and (s.parent_id == ^item.id or s.id == ^item.id)
         )
         |> page(order, user_id, opts)}

      %Item{} ->
        {:error, :no_episodes}

      nil ->
        {:error, :not_found}
    end
  end

  @doc """
  The files behind a movie or episode, with their streams (subtitle files beside them
  included, as external streams), by path. Shows and seasons have none of their own.
  `{:error, :not_found}` for no such item.
  """
  @spec list_files(Scope.t(), integer()) :: {:ok, [MediaFile.t()]} | {:error, :not_found}
  def list_files(%Scope{} = scope, item_id) do
    with %Item{} = item <- get_item(item_id, scope.user.id) || {:error, :not_found} do
      {:ok,
       from(f in MediaFile,
         join: l in "item_files",
         on: l.file_id == f.id,
         where: l.item_id == ^item.id,
         order_by: [f.path, f.id]
       )
       |> Repo.all()
       |> with_sidecars()}
    end
  end

  @doc "The genres and years of a library's shows and movies, for filtering by: sorted, each once."
  @spec library_filters(Scope.t(), integer()) :: %{genres: [String.t()], years: [integer()]}
  def library_filters(%Scope{} = _scope, library_id) do
    top = from(i in Item, where: i.library_id == ^library_id and is_nil(i.parent_id))

    genres =
      from([i] in top, join: m in ItemMetadata, on: m.item_id == i.id, select: m.genres)
      |> Repo.all()
      |> List.flatten()
      |> Enum.uniq()
      |> Enum.sort()

    years =
      from([i] in top,
        where: not is_nil(i.year),
        distinct: true,
        select: i.year,
        order_by: [desc: i.year]
      )
      |> Repo.all()

    %{genres: genres, years: years}
  end

  @doc """
  A page of what to watch next, most recently played first (see `dashboard/1`'s continue
  watching): movies stopped part-way through, and one episode per show.
  """
  @spec continue_watching(Scope.t(), keyword()) :: item_page()
  def continue_watching(%Scope{} = scope, opts) do
    limit = Keyword.get(opts, :limit, 100)
    offset = Keyword.get(opts, :offset, 0)
    # The query has no offset of its own, and what follows the page only counts it.
    all = Repo.query!(@continue_watching, [scope.user.id, -1]).rows |> Enum.map(fn [id] -> id end)
    ids = all |> Enum.drop(offset) |> Enum.take(limit)

    items =
      ItemQuery.items(scope.user.id)
      |> where([item: i], i.id in ^ids)
      |> ItemQuery.all(scope.user.id)
      |> Map.new(&{&1.id, &1})

    %{
      items: Enum.map(ids, &Map.fetch!(items, &1)),
      total: length(all),
      limit: limit,
      offset: offset
    }
  end

  @doc """
  A page of the movies, episodes and audiobooks the user played or started, most recently played first:
  one entry per item, at its last play. Options as `search/3`.
  """
  @spec watch_history(Scope.t(), keyword()) :: item_page()
  def watch_history(%Scope{} = scope, opts) do
    user_id = scope.user.id

    ItemQuery.items(user_id)
    |> join(:inner, [item: i], w in "watch_states",
      as: :history,
      on: w.item_id == i.id and w.user_id == ^user_id
    )
    |> where(
      [item: i, history: w],
      i.type in [:movie, :episode, :audiobook] and not is_nil(w.last_played_at)
    )
    |> page(
      [desc: dynamic([history: w], w.last_played_at), asc: dynamic([item: i], i.id)],
      user_id,
      opts
    )
  end

  @doc """
  The episode after this one: the next in its season, else the first of the
  next numbered season. nil when there is none, or for movies.
  """
  @spec next_episode(Scope.t(), Item.t()) :: Item.t() | nil
  def next_episode(%Scope{} = scope, %Item{type: :episode} = episode) do
    user_id = scope.user.id
    season = Repo.get!(Item, episode.parent_id)

    in_season =
      ItemQuery.items(user_id)
      |> where(
        [item: i],
        i.parent_id == ^season.id and i.episode_number > ^episode.episode_number
      )
      |> order_by([item: i], asc: i.episode_number, asc: i.id)
      |> ItemQuery.one(user_id)

    in_season ||
      ItemQuery.items(user_id)
      |> join(:inner, [item: i], s in Item, as: :season, on: s.id == i.parent_id)
      |> where(
        [season: s],
        s.parent_id == ^season.parent_id and s.season_number > ^season.season_number and
          s.season_number > 0
      )
      |> order_by([item: i, season: s], asc: s.season_number, asc: i.episode_number, asc: i.id)
      |> ItemQuery.one(user_id)
  end

  def next_episode(%Scope{}, %Item{}), do: nil

  @doc """
  Shows and movies in any library whose title contains `query`, ignoring case and
  accents ("amelie" finds "Amélie").

  ## Options

    * `:limit` - at most this many (default 100)
    * `:offset` - how many to skip (default 0)
  """
  @spec search(Scope.t(), String.t(), keyword()) :: item_page()
  def search(%Scope{} = scope, query, opts \\ []) do
    user_id = scope.user.id
    pattern = "%" <> like_escape(String.downcase(String.trim(query))) <> "%"
    folded = "%" <> like_escape(SortTitles.of(query)) <> "%"

    ItemQuery.items(user_id)
    |> where(
      [item: i],
      is_nil(i.parent_id) and
        (fragment("lower(?) LIKE ? ESCAPE '!'", i.title, ^pattern) or
           fragment("? LIKE ? ESCAPE '!'", i.sort_title, ^folded))
    )
    |> page(sort(:title), user_id, opts)
  end

  # '!' escapes LIKE's wildcards, so a search for "100%" means the text.
  @spec like_escape(String.t()) :: String.t()
  defp like_escape(text) do
    text
    |> String.replace("!", "!!")
    |> String.replace("%", "!%")
    |> String.replace("_", "!_")
  end

  ## Watch progress

  @mark_played """
  WITH RECURSIVE tree(id) AS (
    SELECT ?2
    UNION ALL
    SELECT c.id FROM items c JOIN tree ON c.parent_id = tree.id
  )
  INSERT INTO watch_states (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at)
  SELECT ?1, i.id, 0, 1, 1, ?3, ?3
  FROM items i JOIN tree t ON t.id = i.id
  WHERE NOT EXISTS (SELECT 1 FROM items c WHERE c.parent_id = i.id)
  ON CONFLICT (user_id, item_id) DO UPDATE SET
    play_count = play_count + 1 - played,
    played = 1,
    position_ms = 0,
    last_played_at = ?3,
    updated_at = ?3
  """

  @mark_unplayed """
  WITH RECURSIVE tree(id) AS (
    SELECT ?2
    UNION ALL
    SELECT c.id FROM items c JOIN tree ON c.parent_id = tree.id
  )
  DELETE FROM watch_states WHERE user_id = ?1 AND item_id IN (SELECT id FROM tree)
  """

  @doc """
  Marks a movie or episode played (`true`) or forgets it was ever played
  (`false`). For a show or season, every episode in it. Returns the item with
  its new watch state.
  """
  @spec set_watched(Scope.t(), integer(), boolean()) :: {:ok, Item.t()} | {:error, :not_found}
  def set_watched(%Scope{} = scope, item_id, watched?) do
    user_id = scope.user.id

    case Repo.get(Item, item_id) do
      nil ->
        {:error, :not_found}

      _item ->
        if watched?,
          do: Repo.query!(@mark_played, [user_id, item_id, DateTime.utc_now(:second)]),
          else: Repo.query!(@mark_unplayed, [user_id, item_id])

        {:ok, get_item(item_id, user_id)}
    end
  end

  # Under this, a position counts as not started.
  @min_resume_ms 60_000
  # A report this many seconds old or less is the player now, shown on the Playback page.
  @live_report_s 120
  # Past this share of the duration, an item counts as finished.
  @played_fraction 0.9
  # An audiobook's last 10% can be hours: it's finished in its last minute (never before 90%).
  @book_left_ms 60_000

  # One statement, so concurrent reports never upgrade a read lock to a write lock. A report
  # past the end of an item already finished and not restarted (played, at 0) isn't a new play.
  @progress """
  INSERT INTO watch_states (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at)
  VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6)
  ON CONFLICT (user_id, item_id) DO UPDATE SET
    play_count = play_count + CASE WHEN ?4 AND NOT (played AND position_ms = 0) THEN 1 ELSE 0 END,
    played = max(played, ?4),
    position_ms =
      CASE WHEN last_played_at IS NULL OR ?5 >= last_played_at THEN ?3 ELSE position_ms END,
    last_played_at =
      CASE WHEN last_played_at IS NULL OR ?5 >= last_played_at THEN ?5 ELSE last_played_at END,
    updated_at = ?6
  """

  @doc """
  Records where the player is. Players send this every 10-30 seconds while
  playing, and on pause and stop. Under a minute counts as not started; past
  90% of the duration counts as finished (sets `played`, counts one play), or for an audiobook,
  its last minute.
  An item whose duration isn't known is only finished by `set_watched/3`.
  Shows and seasons aren't played themselves (`{:error, :not_playable}`).
  Returns the item with its new watch state.

  `played_at:` when the player was there, for a report sent later: an app playing a download
  offline sends what it played once it's back. A position played before the last one recorded
  (on another device meanwhile) doesn't move the resume point back, though finishing still
  counts. Defaults to now; a time in the future is taken as now.
  """
  @spec report_progress(Scope.t(), integer(), non_neg_integer(), keyword()) ::
          {:ok, Item.t()} | {:error, :not_found | :not_playable}
  def report_progress(%Scope{} = scope, item_id, position_ms, opts \\ []) do
    user_id = scope.user.id
    now = DateTime.utc_now(:second)

    played_at =
      case Keyword.get(opts, :played_at) do
        %DateTime{} = at -> Enum.min([DateTime.truncate(at, :second), now], DateTime)
        nil -> now
      end

    case get_item(item_id, user_id) do
      nil ->
        {:error, :not_found}

      %Item{type: type} when type in [:show, :season] ->
        {:error, :not_playable}

      item ->
        finished? =
          item.duration_ms != nil and item.duration_ms > 0 and
            position_ms >= finished_at(item)

        resume_at = if finished? or position_ms < @min_resume_ms, do: 0, else: position_ms
        # Raw queries bind booleans as text, which SQLite reads as false: pass 1 or 0.
        finished = if finished?, do: 1, else: 0
        Repo.query!(@progress, [user_id, item_id, resume_at, finished, played_at, now])

        # A report of offline playing is history, not something playing now.
        if DateTime.diff(now, played_at) < @live_report_s,
          do: NowPlaying.progress(user_id, item_id, position_ms)

        {:ok, get_item(item_id, user_id)}
    end
  end

  defp finished_at(%Item{type: :audiobook, duration_ms: duration}),
    do: max(duration - @book_left_ms, duration * @played_fraction)

  defp finished_at(%Item{duration_ms: duration}), do: duration * @played_fraction

  ## Playback

  @doc """
  Decides how to play a movie, episode or audiobook part on the requesting device: picks the
  file and tracks, then the cheapest delivery (direct play, remux, or
  transcode). See `Thalia.Media.PlaybackRequest` and `Thalia.Media.Playback`.
  A remux or transcode starts an HLS session (`Thalia.Transcode`).

  An item nothing can play on this device is `{:ok, %Playback{method: :unplayable}}`,
  not an error: `reasons` says why.
  """
  @spec start_playback(Scope.t(), integer(), PlaybackRequest.t()) ::
          {:ok, Playback.t()}
          | {:error, :not_found | Ecto.Changeset.t() | {:unavailable, String.t()}}
          | {:error, {:open_failed | :no_stream_info | :read_failed, String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def start_playback(%Scope{} = scope, item_id, %PlaybackRequest{} = request) do
    log_request(scope, item_id, request)
    started = System.monotonic_time(:millisecond)
    result = decide_and_deliver(scope, item_id, request)
    took = System.monotonic_time(:millisecond) - started

    case result do
      {:ok, %Playback{} = playback} ->
        Logger.info(
          "Item #{item_id}: #{playback.method} ready in #{took} ms" <>
            if(playback.session,
              do: ", session #{String.slice(playback.session, 0, 8)}",
              else: ""
            )
        )

      {:error, reason} ->
        Logger.warning("Item #{item_id}: playback failed after #{took} ms: #{inspect(reason)}")
    end

    result
  end

  defp log_request(scope, item_id, %PlaybackRequest{device: device} = request) do
    policy = device.subtitles || %Device.Subtitles{}

    Logger.info(
      "Item #{item_id}: user #{scope.user.username} asks to play it on #{device.name}: " <>
        "file #{request.file_id || "any"}, audio #{request.audio_stream || "default"}, " <>
        "subtitle #{request.subtitle_stream || "default"}, from #{div(request.start_ms || 0, 1000)} s, " <>
        "max bitrate #{request.max_bitrate || "none"}; device decodes " <>
        "#{device.codecs |> Map.keys() |> Enum.sort() |> Enum.join(" ")}; " <>
        "subtitles convert=#{policy.convert} burn=#{policy.burn} burn_text=#{policy.burn_text}"
    )
  end

  defp decide_and_deliver(scope, item_id, request) do
    prefs = Preferences.get_playback(scope)
    decide = &Decider.decide(&1, request, prefs, Transcode.capabilities())

    with %{item: item, files: files} <- get_watch_info(scope, item_id) || {:error, :not_found},
         request = with_part(item, files, request),
         files = with_sidecars(files),
         {:ok, decision} <- decide.(files),
         {:ok, files, decision} <- with_complexity(scope, files, decision, request, decide),
         {:ok, files} <- with_canvas(files, decision),
         {:ok, burn_text} <- burn_text(scope, decision) do
      file = Enum.find(files, &(&1.id == decision.file_id))

      Logger.info(
        "Item #{item_id} on #{request.device.name}: #{file && file.path}: " <>
          "#{Decision.describe(decision)}; reasons: #{inspect(decision.reasons)}"
      )

      # The query each URL gets: a media token for what it opens, when the client wants them.
      query =
        if request.media_tokens,
          do: &"?t=#{MediaTokens.issue(&1, scope.user.id)}",
          else: fn _grant -> "" end

      with {:ok, %Playback{method: method} = playback} when method != :unplayable <-
             deliver(scope, file, decision, burn_text, request.start_ms || 0, query) do
        NowPlaying.started(
          scope.user.id,
          item_id,
          request.device.name,
          decision,
          playback.session
        )

        {:ok, playback}
      end
    end
  end

  # An audiobook's files are its parts, not versions to pick the cheapest of: without a file
  # asked for, its first part plays. Players ask for each part in turn (see `get_book/2`).
  defp with_part(%Item{type: :audiobook}, [_ | _] = files, %PlaybackRequest{file_id: nil} = r),
    do: %{r | file_id: hd(Thalia.Audiobooks.order(files)).id}

  defp with_part(_item, _files, request), do: request

  # The device burns text subtitles in from some complexity, which the chosen track hasn't been
  # measured for yet: it's measured (which can mean extracting the file's subtitles), and the
  # files decided on again with it.
  defp with_complexity(
         scope,
         files,
         %Decision{subtitle: %{stream_index: index}} = decision,
         request,
         decide
       ) do
    policy = request.device.subtitles || %Device.Subtitles{}
    file = Enum.find(files, &(&1.id == decision.file_id))
    stream = Enum.find(file.streams, &(&1.stream_index == index))

    if policy.burn and policy.burn_text != :none and stream.complexity == nil and
         Decider.text_subtitle?(stream.codec) do
      started = System.monotonic_time(:millisecond)

      with {:ok, source} <- subtitle_source(scope, file.id, index),
           {:ok, level} <- Subtitles.complexity(source.file, source.stream, source.sidecar) do
        Logger.info(
          "Subtitle #{index} (#{stream.codec}) of #{file.path} is #{level}, measured in " <>
            "#{System.monotonic_time(:millisecond) - started} ms; the device burns " <>
            "#{policy.burn_text} and above"
        )

        files = Enum.map(files, &put_stream(&1, file.id, index, %{complexity: level}))
        with {:ok, decision} <- decide.(files), do: {:ok, files, decision}
      end
    else
      {:ok, files, decision}
    end
  end

  defp with_complexity(_scope, files, decision, _request, _decide), do: {:ok, files, decision}

  defp put_stream(%MediaFile{id: id} = file, id, index, changes) do
    streams =
      Enum.map(file.streams, fn
        %MediaStream{stream_index: ^index} = stream -> struct!(stream, changes)
        stream -> stream
      end)

    %{file | streams: streams}
  end

  defp put_stream(file, _id, _index, _changes), do: file

  # A PGS subtitle burned in is drawn on a canvas of its own size, which ffmpeg only learns
  # from its first picture: not measured yet, it's read from the file (through its index) and
  # saved with the stream, so the transcode can be told it up front.
  defp with_canvas(files, %Decision{subtitle: %{delivery: :burn, stream_index: index}} = decision) do
    file = Enum.find(files, &(&1.id == decision.file_id))
    stream = Enum.find(file.streams, &(&1.stream_index == index))

    if stream.codec == "hdmv_pgs_subtitle" and not stream.external and stream.width == nil do
      case Probe.pgs_canvas(file.path, index) do
        {:ok, {width, height}} ->
          Logger.info("Subtitle #{index} of #{file.path} is drawn on #{width}x#{height}")
          save_stream(file.id, index, %{width: width, height: height})
          {:ok, Enum.map(files, &put_stream(&1, file.id, index, %{width: width, height: height}))}

        {:error, {kind, message}} when kind in [:no_index, :no_packet, :no_canvas] ->
          Logger.info(
            "Subtitle #{index} of #{file.path}: its canvas size isn't known (#{message}), " <>
              "so it's burned in on the CPU"
          )

          {:ok, files}

        {:error, _reason} = error ->
          error
      end
    else
      {:ok, files}
    end
  end

  defp with_canvas(files, _decision), do: {:ok, files}

  defp save_stream(file_id, index, changes) do
    file = Repo.get!(MediaFile, file_id)

    file
    |> Ecto.Changeset.change()
    |> Ecto.Changeset.put_embed(:streams, put_stream(file, file_id, index, changes).streams)
    |> Repo.update!()
  end

  # The files libass paints a burned-in text subtitle from; nil for a picture subtitle or none.
  defp burn_text(scope, %Decision{subtitle: %{delivery: :burn, stream_index: index}} = decision) do
    with {:ok, source} <- subtitle_source(scope, decision.file_id, index) do
      if Decider.text_subtitle?(source.stream.codec) do
        with {:ok, files} <- Subtitles.burn_files(source.file, source.stream, source.sidecar) do
          Logger.info(
            "Burning text subtitle #{index} of #{source.file.path} in from #{files.ass}" <>
              if(files.fonts, do: ", fonts in #{files.fonts}", else: ", no embedded fonts")
          )

          {:ok, files}
        end
      else
        {:ok, nil}
      end
    end
  end

  defp burn_text(_scope, _decision), do: {:ok, nil}

  defp deliver(
         _scope,
         _file,
         %Decision{method: :unplayable} = decision,
         _burn_text,
         _start_ms,
         _query
       ),
       do:
         {:ok,
          %Playback{method: :unplayable, file_id: decision.file_id, reasons: decision.reasons}}

  defp deliver(_scope, file, %Decision{method: :direct} = decision, _burn_text, _start_ms, query) do
    url = "/api/v1/files/#{file.id}/stream" <> query.({:file, file.id})
    {:ok, playback(file, decision, url, nil, query)}
  end

  defp deliver(scope, file, %Decision{} = decision, burn_text, start_ms, query) do
    with {:ok, session} <- Transcode.start_session(scope, file, decision, burn_text, start_ms) do
      url = "/api/v1/sessions/#{session}/master.m3u8" <> query.({:session, session})
      {:ok, playback(file, decision, url, session, query)}
    end
  end

  defp playback(file, decision, url, session, query) do
    %Playback{
      method: decision.method,
      file_id: decision.file_id,
      url: url,
      session: session,
      audio_stream: decision.audio && decision.audio.stream_index,
      subtitle: subtitle_track(file, decision.subtitle, query),
      reasons: decision.reasons
    }
  end

  # A subtitle the device loads as a file of its own gets its URL: in the format the
  # device listed (external) or was converted to. Burned in, not shown, or a picture
  # format the device renders from the file it plays: no URL. ASS comes with the fonts
  # the file carries, with the same token.
  defp subtitle_track(_file, nil, _query), do: nil

  defp subtitle_track(file, subtitle, query) do
    format =
      subtitle.delivery in [:external, :convert] && Subtitles.format_of_codec(subtitle.codec)

    if format do
      token = query.({:subtitles, file.id})

      fonts =
        if format == :ass,
          do:
            file
            |> Subtitles.fonts()
            |> Map.keys()
            |> Enum.sort()
            |> Enum.map(&"/api/v1/files/#{file.id}/fonts/#{&1}#{token}"),
          else: []

      %SubtitleTrack{
        stream_index: subtitle.stream_index,
        delivery: subtitle.delivery,
        format: format,
        url: "/api/v1/files/#{file.id}/subtitles/#{subtitle.stream_index}.#{format}#{token}",
        fonts: fonts
      }
    else
      %SubtitleTrack{stream_index: subtitle.stream_index, delivery: subtitle.delivery}
    end
  end

  @doc """
  Where a media file is on disk, for direct play: `{:error, :not_found}` when
  there's no such file, or its path isn't inside one of its library's roots
  any more.
  """
  @spec file_path(Scope.t(), integer()) :: {:ok, String.t()} | {:error, :not_found}
  def file_path(%Scope{} = _scope, file_id) do
    with %MediaFile{} = file <- Repo.get(MediaFile, file_id) || {:error, :not_found},
         %Library{roots: roots} <- Repo.get(Library, file.library_id) |> Repo.preload(:roots),
         path = Path.expand(file.path),
         true <- Enum.any?(roots, &inside?(path, Path.expand(&1.path))) do
      {:ok, path}
    else
      _missing_or_outside -> {:error, :not_found}
    end
  end

  defp inside?(path, root), do: String.starts_with?(path, String.trim_trailing(root, "/") <> "/")

  @doc """
  Subtitle stream `stream_index` of a media file, embedded or a subtitle file next to it
  (then `sidecar` is that file), for `Thalia.Subtitles.subtitle/4`.
  """
  @spec subtitle_source(Scope.t(), integer(), non_neg_integer()) ::
          {:ok, %{file: MediaFile.t(), stream: MediaStream.t(), sidecar: SubtitleFile.t() | nil}}
          | {:error, :not_found}
  def subtitle_source(%Scope{} = _scope, file_id, stream_index) do
    with %MediaFile{} = file <- Repo.get(MediaFile, file_id) || {:error, :not_found} do
      embedded =
        Enum.find(file.streams, &(&1.stream_index == stream_index and &1.type == :subtitle))

      sidecar =
        from(s in SubtitleFile, where: s.file_id == ^file.id, order_by: s.path)
        |> Repo.all()
        |> numbered_sidecars(file)
        |> Enum.find(fn {stream, _sidecar} -> stream.stream_index == stream_index end)

      case {embedded, sidecar} do
        {%MediaStream{} = stream, _} -> {:ok, %{file: file, stream: stream, sidecar: nil}}
        {nil, {stream, sidecar}} -> {:ok, %{file: file, stream: stream, sidecar: sidecar}}
        {nil, nil} -> {:error, :not_found}
      end
    end
  end

  # Each file's sidecar subtitles, appended to its streams as external subtitle streams.
  defp with_sidecars(files) do
    ids = Enum.map(files, & &1.id)

    sidecars =
      from(s in SubtitleFile, where: s.file_id in ^ids, order_by: [s.file_id, s.path])
      |> Repo.all()
      |> Enum.group_by(& &1.file_id)

    Enum.map(files, fn file ->
      external =
        sidecars |> Map.get(file.id, []) |> numbered_sidecars(file) |> Enum.map(&elem(&1, 0))

      %{file | streams: file.streams ++ external}
    end)
  end

  # A file's sidecars (in path order) as external subtitle streams numbered after its own.
  defp numbered_sidecars(sidecars, file) do
    first = file.streams |> Enum.map(& &1.stream_index) |> Enum.max(fn -> -1 end)

    sidecars
    |> Enum.with_index(first + 1)
    |> Enum.map(fn {sidecar, index} ->
      stream = %MediaStream{
        stream_index: index,
        type: :subtitle,
        codec: sidecar.codec,
        language: sidecar.language,
        title: sidecar.title,
        default: sidecar.default,
        forced: sidecar.forced,
        external: true
      }

      {stream, sidecar}
    end)
  end
end

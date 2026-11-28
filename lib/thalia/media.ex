defmodule Thalia.Media do
  @moduledoc """
  Libraries, the items in them, and each user's watch progress: what the
  browsing pages (home, library, movie, show, search, watch) read from, and
  later what the `/api/v1/libraries`, `/items` and `/search` endpoints use.

  > #### Stubs {: .warning}
  >
  > `start_playback/3` is still a stub (see `Thalia.Stub`). Items carry no
  > metadata (overview, genres, rating) or artwork until those are scraped.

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
  alias Thalia.Media.{Item, ItemQuery, Library, MediaFile, Playback, PlaybackRequest}
  alias Thalia.Scanner.SortTitles
  alias Thalia.Stub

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

  @doc "The libraries the user can browse, for the sidebar and home page."
  @spec list_libraries(Scope.t()) :: [Library.t()]
  def list_libraries(%Scope{} = _scope), do: Repo.all(Library)

  @doc "A library by id, or nil."
  @spec get_library(Scope.t(), integer()) :: Library.t() | nil
  def get_library(%Scope{} = _scope, library_id), do: Repo.get(Library, library_id)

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

  # Movies stopped part-way through, and per show either the latest-played episode (if
  # stopped part-way) or the next unplayed one after it (specials aside); latest first.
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
             WHEN l.position_ms > 0 THEN l.id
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

  @doc "A movie or episode with its parents and files, or nil."
  @spec get_watch_info(Scope.t(), integer()) :: watch_info() | nil
  def get_watch_info(%Scope{} = scope, item_id) do
    user_id = scope.user.id

    case get_item(item_id, user_id) do
      %Item{type: type} = item when type in [:movie, :episode] ->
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
      case next_up(show.id, user_id) do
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

  # Where a show is picked up: the episode stopped part-way through, else the first unplayed
  # one after the latest finished, else the first unplayed one. Specials aside.
  @next_up """
  WITH eps AS (
    SELECT e.id, s.season_number AS sn, e.episode_number AS en,
           coalesce(ws.played, 0) AS played, coalesce(ws.position_ms, 0) AS position_ms,
           ws.last_played_at
    FROM items e JOIN items s ON s.id = e.parent_id
    LEFT JOIN watch_states ws ON ws.item_id = e.id AND ws.user_id = ?2
    WHERE e.type = 'episode' AND s.parent_id = ?1
  ),
  latest AS (
    SELECT * FROM eps WHERE last_played_at IS NOT NULL
    ORDER BY last_played_at DESC, sn DESC, en DESC LIMIT 1
  )
  SELECT coalesce(
    (SELECT id FROM latest WHERE position_ms > 0),
    (SELECT n.id FROM eps n, latest l
     WHERE l.played AND NOT n.played AND n.sn >= 1 AND (n.sn, n.en) > (l.sn, l.en)
     ORDER BY n.sn, n.en LIMIT 1),
    (SELECT n.id FROM eps n WHERE NOT n.played AND n.sn >= 1 ORDER BY n.sn, n.en LIMIT 1)
  )
  """

  @spec next_up(integer(), integer()) :: Item.t() | nil
  defp next_up(show_id, user_id) do
    case Repo.query!(@next_up, [show_id, user_id]).rows do
      [[nil]] -> nil
      [[id]] -> get_item(id, user_id)
    end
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
  # Past this share of the duration, an item counts as finished.
  @played_fraction 0.9

  # One statement, so concurrent reports never upgrade a read lock to a write lock. A report
  # past the end of an item already finished and not restarted (played, at 0) isn't a new play.
  @progress """
  INSERT INTO watch_states (user_id, item_id, position_ms, played, play_count, last_played_at, updated_at)
  VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?5)
  ON CONFLICT (user_id, item_id) DO UPDATE SET
    play_count = play_count + CASE WHEN ?4 AND NOT (played AND position_ms = 0) THEN 1 ELSE 0 END,
    played = max(played, ?4),
    position_ms = ?3,
    last_played_at = ?5,
    updated_at = ?5
  """

  @doc """
  Records where the player is. Players send this every 10-30 seconds while
  playing, and on pause and stop. Under a minute counts as not started; past
  90% of the duration counts as finished (sets `played`, counts one play).
  An item whose duration isn't known is only finished by `set_watched/3`.
  Shows and seasons aren't played themselves (`{:error, :not_playable}`).
  Returns the item with its new watch state.
  """
  @spec report_progress(Scope.t(), integer(), non_neg_integer()) ::
          {:ok, Item.t()} | {:error, :not_found | :not_playable}
  def report_progress(%Scope{} = scope, item_id, position_ms) do
    user_id = scope.user.id

    case get_item(item_id, user_id) do
      nil ->
        {:error, :not_found}

      %Item{type: type} when type in [:show, :season] ->
        {:error, :not_playable}

      item ->
        finished? =
          item.duration_ms != nil and item.duration_ms > 0 and
            position_ms >= item.duration_ms * @played_fraction

        resume_at = if finished? or position_ms < @min_resume_ms, do: 0, else: position_ms
        now = DateTime.utc_now(:second)
        # Raw queries bind booleans as text, which SQLite reads as false: pass 1 or 0.
        finished = if finished?, do: 1, else: 0
        Repo.query!(@progress, [user_id, item_id, resume_at, finished, now])
        {:ok, get_item(item_id, user_id)}
    end
  end

  ## Playback

  @doc """
  Decides how to play a movie or episode on the requesting device: picks the
  file and tracks, then the cheapest delivery (direct play, remux, or
  transcode). See `Thalia.Media.PlaybackRequest` and `Thalia.Media.Playback`.

  An item nothing can play on this device is `{:ok, %Playback{method: :unplayable}}`,
  not an error: `reasons` says why.
  """
  @spec start_playback(Scope.t(), integer(), PlaybackRequest.t()) ::
          {:ok, Playback.t()} | {:error, :not_implemented | :not_found | Ecto.Changeset.t()}
  def start_playback(%Scope{} = _scope, _item_id, %PlaybackRequest{} = _request),
    do: Stub.not_implemented()
end

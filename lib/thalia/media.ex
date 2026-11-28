defmodule Thalia.Media do
  @moduledoc """
  Libraries, the items in them, and each user's watch progress: what the
  browsing pages (home, library, movie, show, search, watch) read from, and
  later what the `/api/v1/libraries`, `/items` and `/search` endpoints use.

  > #### Stubs {: .warning}
  >
  > Every function here is a stub (see `Thalia.Stub`): reads return empty
  > data, changes return `{:error, :not_implemented}`. The pages handle the
  > empty cases, so you can implement one function at a time.

  Everything takes the caller's `Thalia.Accounts.Scope` first, so results can
  be per user (watch progress, which libraries they may see).

  Results are domain structs (snake_case, atoms, `DateTime`s). The JSON API
  renders them in calliope's wire format in `ThaliaWeb.API.*JSON`.
  """

  import Ecto.Query

  alias Thalia.Repo
  alias Thalia.Accounts.Scope
  alias Thalia.Media.{Item, Library, MediaFile, Playback, PlaybackRequest}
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

  `:recent` orders by when the item was added. Nothing stores watch progress or genres
  yet, so `:watched` and any `:genre` match nothing, and `:unwatched` matches everything.
  """
  @spec list_library_items(Scope.t(), integer(), keyword()) :: item_page()
  def list_library_items(%Scope{} = _scope, library_id, opts \\ []) do
    limit = Keyword.get(opts, :limit, 100)
    offset = Keyword.get(opts, :offset, 0)

    query =
      from(i in Item, where: i.library_id == ^library_id and is_nil(i.parent_id))
      |> filter_year(Keyword.get(opts, :year))
      |> filter_genre(Keyword.get(opts, :genre))
      |> filter_watch(Keyword.get(opts, :watch, :all))

    items =
      query
      |> sort(Keyword.get(opts, :sort, :title))
      |> limit(^limit)
      |> offset(^offset)
      |> Repo.all()

    %{items: items, total: Repo.aggregate(query, :count), limit: limit, offset: offset}
  end

  @spec filter_year(Ecto.Query.t(), integer() | nil) :: Ecto.Query.t()
  defp filter_year(query, nil), do: query
  defp filter_year(query, year), do: where(query, [i], i.year == ^year)

  # No item has genres until metadata is scraped.
  @spec filter_genre(Ecto.Query.t(), String.t() | nil) :: Ecto.Query.t()
  defp filter_genre(query, nil), do: query
  defp filter_genre(query, _genre), do: where(query, false)

  # No watch progress is stored yet, so nothing is watched.
  @spec filter_watch(Ecto.Query.t(), :all | :watched | :unwatched) :: Ecto.Query.t()
  defp filter_watch(query, :all), do: query
  defp filter_watch(query, :unwatched), do: query
  defp filter_watch(query, :watched), do: where(query, false)

  # Ties break on id, so pages never overlap or skip an item.
  @spec sort(Ecto.Query.t(), :title | :title_desc | :recent | :year_desc) :: Ecto.Query.t()
  defp sort(query, :title), do: order_by(query, [i], asc: i.sort_title, asc: i.id)
  defp sort(query, :title_desc), do: order_by(query, [i], desc: i.sort_title, desc: i.id)
  defp sort(query, :recent), do: order_by(query, [i], desc: i.added_at, desc: i.id)

  defp sort(query, :year_desc),
    do: order_by(query, [i], desc_nulls_last: i.year, asc: i.sort_title, asc: i.id)

  ## Home

  @doc "The home page: what's being watched, and each library's newest additions."
  @spec dashboard(Scope.t()) :: dashboard()
  def dashboard(%Scope{} = _scope) do
    Stub.reply(%{hero: [], rows: [], continue_watching: []})
  end

  ## Items

  @doc "A movie or episode with its parents and files, or nil."
  @spec get_watch_info(Scope.t(), integer()) :: watch_info() | nil
  def get_watch_info(%Scope{} = _scope, _item_id), do: Stub.reply(nil)

  @doc """
  A show with its seasons and one season's episodes, or nil.

  `item_id` may be the show or one of its seasons. `season_id` picks the
  season to show; nil means wherever the viewer is up to.
  """
  @spec get_show_page(Scope.t(), integer(), integer() | nil) :: show_page() | nil
  def get_show_page(%Scope{} = _scope, _item_id, _season_id), do: Stub.reply(nil)

  @doc """
  The episode after this one: the next in its season, else the first of the
  next numbered season. nil when there is none, or for movies.
  """
  @spec next_episode(Scope.t(), Item.t()) :: Item.t() | nil
  def next_episode(%Scope{} = _scope, %Item{} = _item), do: Stub.reply(nil)

  @doc """
  Shows and movies in any library whose title contains `query`.

  ## Options

    * `:limit` - at most this many (default 100)
    * `:offset` - how many to skip (default 0)
  """
  @spec search(Scope.t(), String.t(), keyword()) :: item_page()
  def search(%Scope{} = _scope, _query, opts \\ []), do: Stub.reply(empty_page(opts))

  ## Watch progress

  @doc """
  Marks a movie or episode played (`true`) or forgets it was ever played
  (`false`). For a show or season, every episode in it. Returns the item with
  its new watch state.
  """
  @spec set_watched(Scope.t(), integer(), boolean()) ::
          {:ok, Item.t()} | {:error, :not_implemented | :not_found}
  def set_watched(%Scope{} = _scope, _item_id, _watched?), do: Stub.not_implemented()

  @doc """
  Records where the player is. Players send this every 10-30 seconds while
  playing, and on pause and stop. Under a minute counts as not started; past
  90% of the duration counts as finished (sets `played`, counts one play).
  Returns the item with its new watch state.
  """
  @spec report_progress(Scope.t(), integer(), non_neg_integer()) ::
          {:ok, Item.t()} | {:error, :not_implemented | :not_found}
  def report_progress(%Scope{} = _scope, _item_id, _position_ms), do: Stub.not_implemented()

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

  defp empty_page(opts) do
    %{
      items: [],
      total: 0,
      limit: Keyword.get(opts, :limit, 100),
      offset: Keyword.get(opts, :offset, 0)
    }
  end
end

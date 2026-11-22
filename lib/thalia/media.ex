defmodule Thalia.Media do
  @moduledoc """
  Libraries, the items in them, and each user's watch progress. This is what
  the browsing pages (home, library, movie, show, search, watch) read from.

  > #### Stubs {: .warning}
  >
  > Every function in this module is a stub: it returns empty data, or
  > `{:error, :not_implemented}` for changes. The pages already handle the
  > empty cases, so you can implement one function at a time and watch the
  > matching part of the UI come alive.

  All functions take the caller's `Thalia.Accounts.Scope` first, so the
  results can be per user (watch progress, what they may see).
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub
  alias Thalia.Media.{Item, Library, MediaFile}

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

  @type dashboard :: %{
          hero: [hero_slide()],
          rows: [library_row()],
          continue_watching: [watch_entry()]
        }

  @type item_page :: %{items: [Item.t()], total: non_neg_integer()}

  @typedoc "Everything the movie and watch pages need."
  @type watch_info :: %{
          item: Item.t(),
          season: Item.t() | nil,
          show: Item.t() | nil,
          files: [MediaFile.t()]
        }

  @typedoc """
  A show page. `seasons` lists numbered seasons in order then specials;
  `season` is the one on screen; `up_next` is what the big Play button plays.
  """
  @type show_page :: %{
          show: Item.t(),
          seasons: [Item.t()],
          season: Item.t() | nil,
          episodes: [Item.t()],
          up_next: %{episode: Item.t(), season: Item.t()} | nil
        }

  @typedoc """
  How the browser should play an item, decided from what the device can play.

    * `:direct` - `url` is the file itself
    * `:remux` / `:transcode` - `url` is an HLS master playlist (`.m3u8`)
    * `:unplayable` - `reasons` says why
  """
  @type playback :: %{
          method: :direct | :remux | :transcode | :unplayable,
          url: String.t() | nil,
          start_ms: non_neg_integer(),
          subtitle_url: String.t() | nil,
          reasons: [String.t()]
        }

  ## Libraries

  @doc "The libraries the user can browse, for the sidebar and home page."
  @spec list_libraries(Scope.t()) :: [Library.t()]
  def list_libraries(%Scope{} = _scope), do: Stub.reply([])

  @doc "A library by id, or nil."
  @spec get_library(Scope.t(), integer()) :: Library.t() | nil
  def get_library(%Scope{} = _scope, _library_id), do: Stub.reply(nil)

  @doc """
  A page of a library's shows and movies, by title.

  ## Options

    * `:offset` - how many to skip (default 0)
    * `:limit` - page size (default 60)
  """
  @spec list_library_items(Scope.t(), integer(), keyword()) :: item_page()
  def list_library_items(%Scope{} = _scope, _library_id, _opts \\ []) do
    Stub.reply(%{items: [], total: 0})
  end

  ## Home

  @doc """
  The home page: what's being watched, and each library's newest additions.
  """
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
  Shows and movies whose title contains `query`.

  ## Options

    * `:limit` - at most this many (default 120)
  """
  @spec search(Scope.t(), String.t(), keyword()) :: item_page()
  def search(%Scope{} = _scope, _query, _opts \\ []), do: Stub.reply(%{items: [], total: 0})

  ## Watch progress

  @doc """
  Marks an item, and for shows and seasons every episode in it, as watched
  (`true`) or not (`false`).
  """
  @spec set_watched(Scope.t(), integer(), boolean()) :: :ok | {:error, term()}
  def set_watched(%Scope{} = _scope, _item_id, _watched?), do: Stub.not_implemented()

  @doc """
  Records how far the user got. The player calls this every few seconds
  while playing, and when it pauses or stops.
  """
  @spec report_progress(Scope.t(), integer(), non_neg_integer(), :playing | :paused | :stopped) ::
          :ok
  def report_progress(%Scope{} = _scope, _item_id, _position_ms, _state), do: :ok

  ## Playback

  @doc """
  Decides how an item plays on the requesting device.

  `device` is what the browser reported it can play, from the player hook:

      %{"video" => ["h264", "hevc"], "audio" => ["aac", "opus"],
        "containers" => ["mp4", "webm"], "hls" => true}
  """
  @spec start_playback(Scope.t(), integer(), map()) :: {:ok, playback()} | {:error, term()}
  def start_playback(%Scope{} = _scope, _item_id, _device), do: Stub.not_implemented()
end

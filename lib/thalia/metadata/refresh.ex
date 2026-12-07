defmodule Thalia.Metadata.Refresh do
  @moduledoc """
  Fills `item_metadata` for a library by asking the enabled providers, in chain order,
  about each show (with its seasons and episodes) and each movie. `refresh/1` runs after
  every scan; `refresh_all/1` is an admin's "refresh metadata" (see `Thalia.Metadata.Refresher`).

    * Items refreshed within 30 days by the same chain are skipped; adding, removing,
      reordering or switching a provider makes everything stale, and so does one that was
      down at the last refresh coming back.
    * A provider whose `load/1` fails (down, wrong key) is skipped for the whole refresh;
      one that fails for an item is skipped for that item.
    * An item's saved metadata is only replaced when at least one provider answered.

  Audiobook libraries don't ask the providers, which know nothing about books: each book's
  metadata is read from its files and folder (`Thalia.Metadata.Audiobook`), as if by a
  provider of its own, `"audiobook"`.

  Our folders are worked out from the files, since items don't store one:
  `root/Show (2005)/Season 01/x.mkv` gives the show folder `root/Show (2005)` and the
  season folder `root/Show (2005)/Season 01`; a movie's folder is its file's, unless that
  is a library root (then `movie.nfo` there isn't this movie's).
  """

  import Ecto.Query

  require Logger

  alias Thalia.Media.{Item, Library}
  alias Thalia.Metadata
  alias Thalia.Metadata.{Info, ItemMetadata, ProviderConfig}
  alias Thalia.Repo

  @max_age_days 30
  # Failures kept per provider for the result; the rest are only counted in the log.
  @failures_kept 3

  @type result :: %{
          shows: non_neg_integer(),
          seasons: non_neg_integer(),
          episodes: non_neg_integer(),
          movies: non_neg_integer(),
          audiobooks: non_neg_integer(),
          fresh: non_neg_integer(),
          failures: [String.t()]
        }

  # One provider for this refresh: what `asked` records, its label, module and loaded config.
  @typep link :: %{key: String.t(), name: String.t(), module: module(), config: map()}

  # What the chain knew about one item so far.
  @typep merged :: %{info: Info.t(), sources: [String.t()], answered: boolean()}

  @typep row :: %{
           id: integer(),
           parent_id: integer() | nil,
           type: Item.item_type(),
           title: String.t(),
           year: integer() | nil,
           season_number: integer() | nil,
           episode_number: integer() | nil,
           ids: %{String.t() => String.t()},
           fetched_at: DateTime.t() | nil,
           asked: [String.t()] | nil
         }

  @doc "Refreshes the library's stale shows and movies."
  @spec refresh(integer()) :: result()
  def refresh(library_id), do: refresh(library_id, &stale?/3, fn _done, _total -> :ok end)

  @doc """
  Refreshes every show and movie of the library, however fresh. `progress` is called with
  how many of them are done and how many there are: once before the first, then after each.
  """
  @spec refresh_all(integer(), (non_neg_integer(), non_neg_integer() -> any())) :: result()
  def refresh_all(library_id, progress),
    do: refresh(library_id, fn _row, _asked, _stale_before -> true end, progress)

  defp refresh(library_id, stale?, progress) do
    library = Library |> Repo.get!(library_id) |> Repo.preload(:roots)

    if library.type == :audiobooks,
      do: refresh_audiobooks(library, stale?, progress),
      else: refresh_chain(library, stale?, progress)
  end

  defp refresh_chain(library, stale?, progress) do
    library_id = library.id
    {chain, load_failures} = load_chain(enabled_providers())
    # Only the providers that loaded: one that was down makes its items stale again later.
    asked = Enum.map(chain, & &1.key)

    rows = rows(library_id)
    children = Enum.group_by(rows, & &1.parent_id)
    files = files(library_id)
    roots = Enum.map(library.roots, & &1.path)
    stale_before = DateTime.add(DateTime.utc_now(), -@max_age_days, :day)

    {stale, fresh} =
      children
      |> Map.get(nil, [])
      |> Enum.split_with(&stale?.(&1, asked, stale_before))

    total = length(stale)
    progress.(0, total)

    {counts, failures} =
      stale
      |> Enum.with_index(1)
      |> Enum.reduce(
        {%{shows: 0, seasons: 0, episodes: 0, movies: 0, audiobooks: 0}, load_failures},
        fn
          {row, done}, acc ->
            refreshed = refresh_row(row, acc, chain, children, files, roots, asked)
            progress.(done, total)
            refreshed
        end
      )

    result = Map.merge(counts, %{fresh: length(fresh), failures: kept_failures(failures)})

    Logger.info(
      "Metadata for library #{inspect(library.name)} via #{inspect(Enum.map(chain, & &1.name))}: " <>
        "#{result.shows} shows (#{result.seasons} seasons, #{result.episodes} episodes), " <>
        "#{result.movies} movies refreshed, #{result.fresh} still fresh, " <>
        "#{length(failures)} provider errors"
    )

    result
  end

  @audiobook_source "audiobook"

  defp refresh_audiobooks(library, stale?, progress) do
    asked = [@audiobook_source]
    rows = rows(library.id)
    stale_before = DateTime.add(DateTime.utc_now(), -@max_age_days, :day)
    {stale, fresh} = Enum.split_with(rows, &stale?.(&1, asked, stale_before))
    files = audiobook_files(library.id)
    roots = Enum.map(library.roots, & &1.path)
    # A folder with more than one book's parts in it is no book's own.
    shared =
      files |> Enum.flat_map(fn {_id, fs} -> fs |> Enum.map(&book_dir/1) |> Enum.uniq() end)

    shared = shared |> Enum.frequencies() |> Map.filter(fn {_dir, n} -> n > 1 end)

    total = length(stale)
    progress.(0, total)

    stale
    |> Enum.with_index(1)
    |> Enum.each(fn {row, done} ->
      book_files = Map.get(files, row.id, [])

      dir =
        case book_files |> Enum.map(&book_dir/1) |> Enum.uniq() do
          [dir] -> if Map.has_key?(shared, dir) or root?(roots, dir), do: nil, else: dir
          _none_or_several -> nil
        end

      info = Thalia.Metadata.Audiobook.info(book_files, dir)
      merged = %{info: info, sources: [@audiobook_source], answered: true}
      save!(%{row.id => merged}, asked)
      progress.(done, total)
    end)

    result = %{
      shows: 0,
      seasons: 0,
      episodes: 0,
      movies: 0,
      audiobooks: total,
      fresh: length(fresh),
      failures: []
    }

    Logger.info(
      "Metadata for library #{inspect(library.name)}: #{total} audiobooks read, " <>
        "#{result.fresh} still fresh"
    )

    result
  end

  # The folder a part is in; a disc folder's parent.
  defp book_dir(%{path: path}) do
    dir = Path.dirname(path)
    if Thalia.Audiobooks.disc_folder(Path.basename(dir)), do: Path.dirname(dir), else: dir
  end

  # Each book's files, with what reading their metadata needs.
  defp audiobook_files(library_id) do
    from(l in "item_files",
      join: f in Thalia.Media.MediaFile,
      on: f.id == l.file_id,
      join: i in Item,
      on: i.id == l.item_id,
      where: i.library_id == ^library_id and i.type == :audiobook,
      select: {l.item_id, f}
    )
    |> Repo.all()
    |> Enum.group_by(&elem(&1, 0), &elem(&1, 1))
  end

  defp enabled_providers do
    Repo.all(from p in ProviderConfig, where: p.enabled, order_by: [p.position, p.id])
  end

  # Each provider's load/1; one that fails is left out of the chain.
  @spec load_chain([ProviderConfig.t()]) :: {[link()], [{String.t(), String.t()}]}
  defp load_chain(providers) do
    Enum.reduce(providers, {[], []}, fn provider, {chain, failures} ->
      module = Metadata.module(provider)

      case module.load(Metadata.provider_config(provider)) do
        {:ok, config} ->
          link = %{
            key: "#{provider.kind}:#{provider.id}",
            name: provider.name,
            module: module,
            config: config
          }

          {chain ++ [link], failures}

        {:error, reason} ->
          Logger.warning("Metadata: not using #{provider.name} for this refresh: #{reason}")
          {chain, [{provider.name, reason} | failures]}
      end
    end)
  end

  defp stale?(%{fetched_at: nil}, _asked, _stale_before), do: true

  defp stale?(row, asked, stale_before) do
    row.asked != asked or DateTime.before?(row.fetched_at, stale_before)
  end

  # --- shows ---------------------------------------------------------------------------

  defp show_tree(chain, row, children, files, roots, failures) do
    seasons = Map.get(children, row.id, [])
    episodes_of = fn season -> Map.get(children, season.id, []) end

    show_dir =
      Enum.find_value(seasons, fn season ->
        Enum.find_value(episodes_of.(season), fn episode ->
          Enum.find_value(Map.get(files, episode.id, []), &top_folder(roots, &1))
        end)
      end)

    show = %{item_id: row.id, title: row.title, year: row.year, ids: row.ids, dir: show_dir}

    # Ids an earlier provider found help later ones match: ours win over theirs.
    {merged, show, failures} =
      Enum.reduce(chain, {new_merged(), show, failures}, fn link, {merged, show, failures} ->
        case link.module.show(link.config, show) do
          {:ok, info} ->
            merged = add(merged, link.name, info)
            {merged, %{show | ids: Map.merge(merged.info.ids, show.ids)}, failures}

          {:error, reason} ->
            {merged, show, failed(failures, link.name, reason)}
        end
      end)

    Enum.reduce(seasons, {%{row.id => merged}, failures}, fn season, {results, failures} ->
      {season_results, failures} =
        season(chain, show, season, episodes_of.(season), files, failures)

      {Map.merge(results, season_results), failures}
    end)
  end

  defp season(chain, show, season, episodes, files, failures) do
    episode_files = Map.new(episodes, &{&1.episode_number, Map.get(files, &1.id, [])})

    # The episodes' own folder, unless they sit loose in the show folder
    season_dir =
      Enum.find_value(episodes, fn episode ->
        with [file | _] <- Map.get(files, episode.id, []),
             dir when dir != show.dir and show.dir != nil <- Path.dirname(file) do
          dir
        else
          _ -> nil
        end
      end)

    ref = %{
      item_id: season.id,
      number: season.season_number,
      dir: season_dir,
      episode_files: episode_files
    }

    start = {new_merged(), Map.new(episodes, &{&1.episode_number, new_merged()}), failures}

    {season_merged, episodes_merged, failures} =
      Enum.reduce(chain, start, fn link, {season_merged, episodes_merged, failures} ->
        case link.module.season(link.config, show, ref) do
          {:ok, answer} ->
            episodes_merged =
              Map.new(episodes_merged, fn {number, merged} ->
                {number, add(merged, link.name, Map.get(answer.episodes, number, %Info{}))}
              end)

            {add(season_merged, link.name, answer.season), episodes_merged, failures}

          {:error, reason} ->
            {season_merged, episodes_merged, failed(failures, link.name, reason)}
        end
      end)

    results =
      Map.new(episodes, &{&1.id, Map.fetch!(episodes_merged, &1.episode_number)})
      |> Map.put(season.id, season_merged)

    {results, failures}
  end

  # --- movies --------------------------------------------------------------------------

  defp movie(chain, row, files, roots, failures) do
    dir =
      case files do
        [file | _] -> if root?(roots, Path.dirname(file)), do: nil, else: Path.dirname(file)
        [] -> nil
      end

    movie = %{
      item_id: row.id,
      title: row.title,
      year: row.year,
      ids: row.ids,
      dir: dir,
      files: files
    }

    {merged, _movie, failures} =
      Enum.reduce(chain, {new_merged(), movie, failures}, fn link, {merged, movie, failures} ->
        case link.module.movie(link.config, movie) do
          {:ok, info} ->
            merged = add(merged, link.name, info)
            {merged, %{movie | ids: Map.merge(merged.info.ids, movie.ids)}, failures}

          {:error, reason} ->
            {merged, movie, failed(failures, link.name, reason)}
        end
      end)

    {%{row.id => merged}, failures}
  end

  # --- merging -------------------------------------------------------------------------

  @spec new_merged() :: merged()
  defp new_merged, do: %{info: %Info{}, sources: [], answered: false}

  @spec add(merged(), String.t(), Info.t()) :: merged()
  defp add(merged, name, info) do
    if Info.empty?(info) do
      %{merged | answered: true}
    else
      %{info: Info.fill(merged.info, info), sources: merged.sources ++ [name], answered: true}
    end
  end

  defp failed(failures, name, reason) do
    Logger.warning("Metadata: #{name}: #{reason}")
    [{name, reason} | failures]
  end

  defp kept_failures(failures) do
    failures
    |> Enum.reverse()
    |> Enum.group_by(&elem(&1, 0), &elem(&1, 1))
    |> Enum.flat_map(fn {name, reasons} ->
      reasons |> Enum.take(@failures_kept) |> Enum.map(&"#{name}: #{&1}")
    end)
  end

  # --- storage -------------------------------------------------------------------------

  # Writes every item some provider answered for; keeps what nobody could answer.
  @spec save!(%{integer() => merged()}, [String.t()]) :: :ok
  defp save!(results, asked) do
    now = DateTime.utc_now(:second)

    rows =
      for {item_id, %{answered: true} = merged} <- results do
        info = merged.info

        %{
          item_id: item_id,
          title: info.title,
          overview: info.overview,
          genres: info.genres,
          rating: info.rating,
          air_date: info.air_date,
          network: info.network,
          imdb_id: info.ids["imdb"],
          tmdb_id: info.ids["tmdb"],
          tvdb_id: info.ids["tvdb"],
          collection_id: info.ids["collection"],
          collection_name: info.ids["collection-name"],
          content_rating: info.content_rating,
          original_title: info.original_title,
          status: info.status,
          trailer_url: info.trailer_url,
          ratings: info.ratings,
          people: info.people,
          images: info.images,
          sources: merged.sources,
          asked: asked,
          fetched_at: now
        }
      end

    rows
    |> Enum.chunk_every(500)
    |> Enum.each(
      &Repo.insert_all(ItemMetadata, &1, on_conflict: :replace_all, conflict_target: :item_id)
    )
  end

  @spec rows(integer()) :: [row()]
  defp rows(library_id) do
    from(i in Item,
      left_join: m in ItemMetadata,
      on: m.item_id == i.id,
      where: i.library_id == ^library_id,
      order_by: [i.sort_title, i.season_number, i.episode_number],
      select: %{
        id: i.id,
        parent_id: i.parent_id,
        type: i.type,
        title: i.title,
        year: i.year,
        season_number: i.season_number,
        episode_number: i.episode_number,
        imdb: coalesce(i.imdb_id, m.imdb_id),
        tmdb: coalesce(i.tmdb_id, m.tmdb_id),
        tvdb: coalesce(i.tvdb_id, m.tvdb_id),
        fetched_at: m.fetched_at,
        asked: m.asked
      }
    )
    |> Repo.all()
    |> Enum.map(fn row ->
      ids =
        %{"imdb" => row.imdb, "tmdb" => row.tmdb, "tvdb" => row.tvdb}
        |> Map.reject(fn {_type, id} -> is_nil(id) end)

      row |> Map.drop([:imdb, :tmdb, :tvdb]) |> Map.put(:ids, ids)
    end)
  end

  # Each item's file paths, sorted
  @spec files(integer()) :: %{integer() => [String.t()]}
  defp files(library_id) do
    from(l in "item_files",
      join: f in "media_files",
      on: f.id == l.file_id,
      join: i in Item,
      on: i.id == l.item_id,
      where: i.library_id == ^library_id,
      order_by: f.path,
      select: {l.item_id, f.path}
    )
    |> Repo.all()
    |> Enum.group_by(&elem(&1, 0), &elem(&1, 1))
  end

  # root/Show (2005)/Season 01/x.mkv -> root/Show (2005); nil for files directly in a root
  @spec top_folder([String.t()], String.t()) :: String.t() | nil
  defp top_folder(roots, file) do
    roots
    |> Enum.filter(&under?(file, &1))
    |> Enum.max_by(&String.length/1, fn -> nil end)
    |> case do
      nil ->
        nil

      root ->
        case Path.split(Path.relative_to(file, root)) do
          [folder, _ | _] -> Path.join(root, folder)
          _ -> nil
        end
    end
  end

  defp under?(file, root), do: Path.relative_to(file, root) != file

  defp root?(roots, dir), do: Enum.any?(roots, &(Path.relative_to(dir, &1) == "."))

  # One top-level title: a show with its seasons and episodes, or a movie.
  defp refresh_row(%{type: :show} = row, {counts, failures}, chain, children, files, roots, asked) do
    {results, failures} = show_tree(chain, row, children, files, roots, failures)
    save!(results, asked)
    seasons = Map.get(children, row.id, [])
    episodes = Enum.sum_by(seasons, &length(Map.get(children, &1.id, [])))

    {%{
       counts
       | shows: counts.shows + 1,
         seasons: counts.seasons + length(seasons),
         episodes: counts.episodes + episodes
     }, failures}
  end

  defp refresh_row(
         %{type: :movie} = row,
         {counts, failures},
         chain,
         _children,
         files,
         roots,
         asked
       ) do
    {results, failures} = movie(chain, row, Map.get(files, row.id, []), roots, failures)
    save!(results, asked)
    {%{counts | movies: counts.movies + 1}, failures}
  end
end

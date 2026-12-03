defmodule Thalia.Segments.Detector do
  @moduledoc """
  Finds a library's intros, credits and recaps, in the files not looked through yet (or changed
  since, or looked through by an older version):

    1. chapter titles (`Thalia.Segments.Chapters`), in every such file;
    2. where ffmpeg has chromaprint, the audio of each season with such an episode: every
       episode's fingerprints (`Thalia.Segments.Fingerprint`) are compared with its next two
       episodes', and the stretch they share is its intro, or its credits, when enough of the
       comparisons agree where it is and it's a plausible length and place.

  A new finding replaces an old one only if it's as sure (see `Thalia.Segments.Segment`);
  a looked-through file that changed loses all but its manual segments first.
  """

  import Ecto.Query

  require Logger

  alias Thalia.Media.{Item, MediaFile}
  alias Thalia.Repo
  alias Thalia.Segments.{Analysis, Chapters, Fingerprint, Matcher, Segment}

  # What the files were looked through with: a file looked through with less is done again.
  @chapters_version 1
  @fingerprints_version 2

  @neighbours 2
  @agree_ms 5_000
  @min_ms 15_000
  @max_intro_ms 180_000
  @max_credits_ms 600_000
  @max_intro_start_ms 8 * 60_000
  # Credits ending this close to the end are taken to run to it
  @credits_to_end_ms 45_000
  # Measured: where the shared stretch starts and ends against where the intro does
  @start_bias_ms 1_550
  @end_bias_ms 60

  @typedoc "An intro or credits found by fingerprints, as `save/2` writes it."
  @type fingerprinted :: %{
          type: :intro | :credits,
          start_ms: integer(),
          end_ms: integer(),
          source: :fingerprint,
          confidence: float()
        }

  @type phase :: :chapters | :fingerprints
  @type progress ::
          (phase(), non_neg_integer(), non_neg_integer(), String.t() | nil -> any())
  @type result :: %{
          files: non_neg_integer(),
          seasons: non_neg_integer(),
          segments: non_neg_integer()
        }

  @doc """
  Looks through the library. `progress` is told the phase, how much of it is done, of how much,
  and in the fingerprint phase the season being compared (`"Show · Season 2"`).
  """
  @spec analyse(integer(), progress()) :: result()
  def analyse(library_id, progress) do
    fingerprints? = Fingerprint.available?()
    version = if fingerprints?, do: @fingerprints_version, else: @chapters_version
    episodes = episode_files(library_id)
    movies = movie_files(library_id)
    files = Enum.map(episodes, & &1.file) ++ Enum.map(movies, & &1.file)
    pending = pending(files, version)

    if MapSet.size(pending) == 0 do
      %{files: 0, seasons: 0, segments: 0}
    else
      Logger.info(
        "Segments for library #{library_id}: #{MapSet.size(pending)} file(s) to look through"
      )

      forget_changed(pending)

      chapters =
        Enum.map(episodes, &{&1.file, true}) ++ Enum.map(movies, &{&1.file, false})

      todo = Enum.filter(chapters, fn {file, _episode?} -> MapSet.member?(pending, file.id) end)
      progress.(:chapters, 0, length(todo), nil)

      from_chapters =
        todo
        |> Enum.with_index(1)
        |> Enum.map(fn {{file, episode?}, done} ->
          found = Chapters.classify(file.chapters, episode?, file.duration_ms)
          saved = Enum.count(found, &save(file.id, &1))
          progress.(:chapters, done, length(todo), nil)
          saved
        end)
        |> Enum.sum()

      {seasons, from_fingerprints} =
        if fingerprints?, do: from_fingerprints(episodes, pending, progress), else: {0, 0}

      now = DateTime.utc_now(:second)

      rows =
        for file <- files, MapSet.member?(pending, file.id) do
          %{
            file_id: file.id,
            size_bytes: file.size_bytes,
            mtime: file.mtime,
            version: version,
            analyzed_at: now
          }
        end

      # Chunked: SQLite limits the number of parameters in one statement.
      for chunk <- Enum.chunk_every(rows, 500) do
        Repo.insert_all(Analysis, chunk,
          on_conflict: {:replace_all_except, [:file_id]},
          conflict_target: :file_id
        )
      end

      found = from_chapters + from_fingerprints

      Logger.info(
        "Segments for library #{library_id}: #{MapSet.size(pending)} file(s), " <>
          "#{seasons} season(s) compared, #{found} segment(s) found"
      )

      %{files: MapSet.size(pending), seasons: seasons, segments: found}
    end
  end

  # The ids of the files not looked through as they are now, with this version.
  defp pending(files, version) do
    analysed =
      files
      |> Enum.map(& &1.id)
      |> Enum.chunk_every(500)
      |> Enum.flat_map(&Repo.all(from a in Analysis, where: a.file_id in ^&1))
      |> Map.new(&{&1.file_id, &1})

    files
    |> Enum.reject(fn file ->
      case analysed[file.id] do
        nil -> false
        a -> a.size_bytes == file.size_bytes and a.mtime == file.mtime and a.version >= version
      end
    end)
    |> MapSet.new(& &1.id)
  end

  # What was found in a file before it changed is no longer where it was.
  defp forget_changed(pending) do
    for chunk <- Enum.chunk_every(MapSet.to_list(pending), 500) do
      Repo.delete_all(from s in Segment, where: s.file_id in ^chunk and s.source != ^:manual)
    end
  end

  defp from_fingerprints(episodes, pending, progress) do
    due =
      episodes
      |> Enum.chunk_by(& &1.season_id)
      |> Enum.filter(fn season ->
        length(season) >= 2 and Enum.any?(season, &MapSet.member?(pending, &1.file.id))
      end)

    due
    |> Enum.with_index()
    |> Enum.reduce({0, 0}, fn {season, n}, {seasons, found} ->
      label = hd(season).season_label
      progress.(:fingerprints, n, length(due), label)
      saved = compare_season(season)
      Logger.info("Segments: #{label}: #{saved} segment(s)")
      progress.(:fingerprints, n + 1, length(due), nil)
      {seasons + 1, found + saved}
    end)
  end

  defp compare_season(season) do
    ordered = Enum.sort_by(season, &{&1.episode_number || :infinity, &1.file.id})
    concurrency = Keyword.get(Application.get_env(:thalia, :segments, []), :threads, 4)

    for region <- [:intro, :credits] do
      prints =
        ordered
        |> Task.async_stream(&fingerprint(&1.file, region),
          max_concurrency: concurrency,
          timeout: :infinity
        )
        |> Enum.map(fn {:ok, print} -> print end)
        |> List.to_tuple()

      count = tuple_size(prints)

      candidates =
        for i <- 0..(count - 1)//1,
            j <- (i + 1)..min(count - 1, i + @neighbours)//1,
            a = elem(prints, i),
            b = elem(prints, j),
            match = Matcher.longest_shared(a.items, b.items, max_shift(), min_items()),
            reduce: %{} do
          candidates ->
            candidates
            |> Map.update(
              i,
              [candidate(a, match.a_start, match.a_end)],
              &[candidate(a, match.a_start, match.a_end) | &1]
            )
            |> Map.update(
              j,
              [candidate(b, match.b_start, match.b_end)],
              &[candidate(b, match.b_start, match.b_end) | &1]
            )
        end

      ordered
      |> Enum.with_index()
      |> Enum.count(fn {episode, i} ->
        case consensus(region, Map.get(candidates, i, []), episode.file.duration_ms) do
          nil -> false
          segment -> save(episode.file.id, segment)
        end
      end)
    end
    |> Enum.sum()
  end

  # nil when there's none; a failure is logged, and the episode left out of the comparisons.
  defp fingerprint(file, region) do
    case Fingerprint.of(file, region) do
      {:ok, print} ->
        %{print | items: Matcher.without_silence(print.items)}

      :none ->
        nil

      {:error, message} ->
        Logger.warning("Segments: #{message}")
        nil
    end
  end

  defp candidate(print, first, last) do
    item_ms = Matcher.item_ms()

    {print.offset_ms + round(first * item_ms) + @start_bias_ms,
     print.offset_ms + round((last + 1) * item_ms) + @end_bias_ms}
  end

  defp min_items, do: trunc(15_000 / Matcher.item_ms())
  defp max_shift, do: trunc(180_000 / Matcher.item_ms())

  @doc false
  # Where most of an episode's comparisons put its intro or credits, if it's plausible there.
  @spec consensus(Fingerprint.region(), [{integer(), integer()}], non_neg_integer() | nil) ::
          fingerprinted() | nil
  def consensus(_region, [], _duration_ms), do: nil

  def consensus(region, candidates, duration_ms) do
    median_start = median(Enum.map(candidates, &elem(&1, 0)))
    median_end = median(Enum.map(candidates, &elem(&1, 1)))

    agreeing =
      Enum.filter(candidates, fn {start, stop} ->
        abs(start - median_start) <= @agree_ms and abs(stop - median_end) <= @agree_ms
      end)

    if agreeing == [] do
      nil
    else
      start = median(Enum.map(agreeing, &elem(&1, 0)))
      duration = duration_ms || 0
      stop = median(Enum.map(agreeing, &elem(&1, 1)))
      stop = if duration > 0, do: min(stop, duration), else: stop

      confidence =
        case length(agreeing) do
          1 -> 0.65
          2 -> 0.8
          _ -> 0.95
        end

      plausible(region, start, stop, duration, confidence)
    end
  end

  defp plausible(:intro, start, stop, _duration, confidence) do
    if (stop - start) in @min_ms..@max_intro_ms and start <= @max_intro_start_ms,
      do: found(:intro, start, stop, confidence)
  end

  defp plausible(:credits, start, stop, duration, confidence) do
    if (stop - start) in @min_ms..@max_credits_ms and
         not (duration > 0 and start < div(duration, 2)) do
      stop = if duration > 0 and duration - stop < @credits_to_end_ms, do: duration, else: stop
      found(:credits, start, stop, confidence)
    end
  end

  defp found(type, start, stop, confidence),
    do: %{type: type, start_ms: start, end_ms: stop, source: :fingerprint, confidence: confidence}

  defp median(values), do: values |> Enum.sort() |> Enum.at(div(length(values), 2))

  # Replaces the file's segment of that type, unless it's manual or surer. Whether it did.
  defp save(file_id, found) do
    row = Map.merge(found, %{file_id: file_id, created_at: DateTime.utc_now(:second)})

    replace =
      from s in Segment,
        where: s.source != ^:manual and s.confidence <= fragment("excluded.confidence"),
        update: [
          set: [
            start_ms: fragment("excluded.start_ms"),
            end_ms: fragment("excluded.end_ms"),
            source: fragment("excluded.source"),
            confidence: fragment("excluded.confidence"),
            created_at: fragment("excluded.created_at")
          ]
        ]

    {count, _} =
      Repo.insert_all(Segment, [row], on_conflict: replace, conflict_target: [:file_id, :type])

    count > 0
  end

  defp episode_files(library_id) do
    from(e in Item,
      join: season in Item,
      on: season.id == e.parent_id,
      join: show in Item,
      on: show.id == season.parent_id,
      join: l in "item_files",
      on: l.item_id == e.id,
      join: f in MediaFile,
      on: f.id == l.file_id,
      where: e.type == :episode and e.library_id == ^library_id and is_nil(f.probe_error),
      order_by: [season.id, e.episode_number, f.id],
      select: %{
        season_id: season.id,
        season_label: {show.title, season.title, season.season_number},
        episode_number: e.episode_number,
        file: f
      }
    )
    |> Repo.all()
    |> Enum.map(fn %{season_label: {show, title, number}} = episode ->
      %{episode | season_label: "#{show} · #{title || "Season #{number}"}"}
    end)
  end

  defp movie_files(library_id) do
    from(m in Item,
      join: l in "item_files",
      on: l.item_id == m.id,
      join: f in MediaFile,
      on: f.id == l.file_id,
      where: m.type == :movie and m.library_id == ^library_id and is_nil(f.probe_error),
      order_by: f.id,
      select: %{file: f}
    )
    |> Repo.all()
  end
end

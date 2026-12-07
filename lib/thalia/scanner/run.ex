defmodule Thalia.Scanner.Run do
  alias Thalia.Scanner.{Organize, Sidecars}
  alias Thalia.{Keyframes, Probe}
  alias Thalia.Media.{MediaFile, SubtitleFile}
  alias Thalia.Media.LibraryRoot
  alias Thalia.Libraries.Scan
  alias Thalia.Media.Library
  alias Thalia.Libraries
  alias Thalia.Repo

  import Ecto.Query

  # 2: chapters, 3: tags
  @probe_version 3

  @video_exts ~w(.mkv .mp4 .m4v .avi .mov .ts .webm)
  # What audiobook libraries hold instead of videos.
  @audio_exts ~w(.m4b .m4a .mp3 .aac .flac .ogg .oga .opus .wma .wav .aiff .mka)
  @typedoc "A video (or, in an audiobook library, audio) file on disk"
  @type disk_file :: %{path: String.t(), size: integer(), mtime: DateTime.t()}

  # Probed files saved per insert.
  @probe_batch 25

  # Progress is broadcast at most this often. A count of files can't set the
  # pace: a fast disk walks thousands a second, and every broadcast re-renders
  # the admin pages, queueing the user's clicks behind it.
  @broadcast_every_ms 250

  @spec run(Scan.t()) :: {:ok, Scan.t()}
  def run(%Scan{} = scan) do
    library = Repo.get!(Library, scan.library_id) |> Repo.preload(:roots)
    {on_disk, subtitles, scan} = walk(library.roots, media_exts(library.type), scan)
    known = known_files(library.id)

    {new, changed, unchanged, removed} = diff(on_disk, known)
    delete!(removed)

    scan =
      broadcast(%{
        scan
        | files_unchanged: length(unchanged),
          files_removed: length(removed)
      })

    # One timestamp for every file this scan probes.
    now = DateTime.utc_now(:second)

    # Each batch is saved as it's probed, so a scan that stops keeps its work.
    # The scanner broadcasts the final counts when the scan finishes.
    {scan, _last_at} =
      (tag(new, :added) ++ tag(changed, :changed))
      |> probe_all()
      |> Stream.chunk_every(@probe_batch)
      |> Enum.reduce({scan, now_ms()}, fn batch, {scan, last_at} ->
        upsert!(
          Enum.map(batch, fn {_kind, file, result} -> to_row(library.id, file, result, now) end)
        )

        scan = Enum.reduce(batch, scan, &count/2)
        {scan, maybe_broadcast(scan, last_at)}
      end)

    sync_subtitles!(library.id, subtitles)
    Organize.organize(scan.library_id)
    Thalia.Metadata.Refresh.refresh(scan.library_id)

    # Last, as it reads whole files: the library is browsable meanwhile.
    {scan, _last_at} =
      Keyframes.read_library(scan.library_id, {scan, now_ms()}, fn done, total, {scan, last_at} ->
        scan = %{scan | keyframes_total: total, keyframes_done: done}
        {scan, maybe_broadcast(scan, last_at)}
      end)

    {:ok, scan}
  end

  # The videos and subtitle files under the roots. Counts files_found (videos) as the walk
  # goes. The final count isn't broadcast here: run/1 broadcasts it straight after, with the
  # diff's counts.
  @spec walk([LibraryRoot.t()], [String.t()], Scan.t()) ::
          {[disk_file()], [disk_file()], Scan.t()}
  defp walk(roots, exts, scan) do
    {files, {scan, _last_at}} =
      roots
      |> Stream.flat_map(&walk_dir(&1.path, exts))
      |> Enum.map_reduce({scan, now_ms()}, fn
        {:video, _file} = found, {scan, last_at} ->
          scan = %{scan | files_found: scan.files_found + 1}
          {found, {scan, maybe_broadcast(scan, last_at)}}

        {:subtitle, _file} = found, acc ->
          {found, acc}
      end)

    {videos, subtitles} = Enum.split_with(files, &match?({:video, _}, &1))
    {Enum.map(videos, &elem(&1, 1)), Enum.map(subtitles, &elem(&1, 1)), scan}
  end

  # Broadcasts when @broadcast_every_ms has passed since last_at. Returns the
  # time of the latest broadcast.
  defp maybe_broadcast(scan, last_at) do
    now = now_ms()

    if now - last_at >= @broadcast_every_ms do
      broadcast(scan)
      now
    else
      last_at
    end
  end

  defp now_ms, do: System.monotonic_time(:millisecond)

  # Lazy: a directory is listed only when the stream reaches it.
  # Raw file calls, made from this process. File.ls!/File.lstat! are calls to the VM's one
  # file server, which does each operation itself: on a slow network share, every other
  # file operation in the app (code reloading, static files, images) queued behind the walk
  # and the pages froze.
  defp walk_dir(directory, exts) do
    directory
    |> list_dir!()
    |> Stream.flat_map(fn name ->
      path = Path.join(directory, name)
      stat = lstat!(path)

      case stat.type do
        :directory ->
          walk_dir(path, exts)

        :regular ->
          file = %{path: path, size: stat.size, mtime: DateTime.from_unix!(stat.mtime)}

          cond do
            media?(name, exts) -> [{:video, file}]
            Sidecars.subtitle?(name) -> [{:subtitle, file}]
            true -> []
          end

        _symlink_or_device ->
          []
      end
    end)
  end

  # :file has no raw list_dir; :prim_file's is the one the file server itself calls.
  defp list_dir!(directory) do
    case :prim_file.list_dir(directory) do
      {:ok, names} ->
        Enum.map(names, &IO.chardata_to_string/1)

      {:error, reason} ->
        raise File.Error, reason: reason, action: "list directory", path: directory
    end
  end

  defp lstat!(path) do
    case :file.read_link_info(path, [:raw, time: :posix]) do
      {:ok, info} -> File.Stat.from_record(info)
      {:error, reason} -> raise File.Error, reason: reason, action: "read file stats", path: path
    end
  end

  defp known_files(library_id) do
    from(f in MediaFile, where: f.library_id == ^library_id)
    |> Repo.all()
    |> Map.new(fn it ->
      {it.path,
       %{path: it.path, size: it.size_bytes, mtime: it.mtime, probe_version: it.probe_version}}
    end)
  end

  defp diff(on_disk, known) do
    disk_paths = MapSet.new(on_disk, & &1.path)
    {new, existing} = Enum.split_with(on_disk, &(not Map.has_key?(known, &1.path)))
    {unchanged, changed} = Enum.split_with(existing, &same?(&1, Map.fetch!(known, &1.path)))
    removed = known |> Map.keys() |> Enum.reject(&MapSet.member?(disk_paths, &1))

    {new, changed, unchanged, removed}
  end

  defp upsert!(rows) do
    Repo.insert_all(MediaFile, rows,
      on_conflict: {:replace_all_except, [:id, :added_at]},
      conflict_target: :path
    )

    :ok
  end

  # Chunked: SQLite limits the number of parameters in one statement.
  defp delete!(paths) do
    for chunk <- Enum.chunk_every(paths, 500) do
      Repo.delete_all(from f in MediaFile, where: f.path in ^chunk)
    end

    :ok
  end

  # Pairs the subtitle files with the library's videos and brings subtitle_files in line.
  # After the media files are saved, so new ones have ids to pair subtitles with.
  defp sync_subtitles!(library_id, found) do
    videos =
      from(f in MediaFile, where: f.library_id == ^library_id, select: {f.path, f.id})
      |> Repo.all()
      |> Map.new()

    rows = Sidecars.match(videos, found)

    # Chunked: SQLite limits the number of parameters in one statement.
    for chunk <- Enum.chunk_every(rows, 500) do
      Repo.insert_all(SubtitleFile, chunk,
        on_conflict: {:replace_all_except, [:id]},
        conflict_target: [:file_id, :path]
      )
    end

    kept = MapSet.new(rows, &{&1.file_id, &1.path})

    gone =
      from(s in SubtitleFile,
        join: f in MediaFile,
        on: f.id == s.file_id,
        where: f.library_id == ^library_id,
        select: {s.id, s.file_id, s.path}
      )
      |> Repo.all()
      |> Enum.reject(fn {_id, file_id, path} -> MapSet.member?(kept, {file_id, path}) end)
      |> Enum.map(fn {id, _file_id, _path} -> id end)

    for chunk <- Enum.chunk_every(gone, 500) do
      Repo.delete_all(from s in SubtitleFile, where: s.id in ^chunk)
    end

    :ok
  end

  # A file read by an older prober counts as changed, so it's probed again.
  defp same?(on_disk, known) do
    on_disk.size == known.size && on_disk.mtime == known.mtime &&
      known.probe_version == @probe_version
  end

  defp media?(name, exts), do: String.downcase(Path.extname(name)) in exts

  defp media_exts(:audiobooks), do: @audio_exts
  defp media_exts(_movies_or_shows), do: @video_exts

  defp broadcast(scan), do: tap(scan, &Libraries.broadcast_scan/1)

  defp tag(files, kind), do: Enum.map(files, &{kind, &1})

  defp probe_all(files) do
    files
    |> Task.async_stream(fn {kind, file} -> {kind, file, Probe.probe(file.path)} end,
      max_concurrency: System.schedulers_online(),
      ordered: false,
      timeout: :infinity
    )
    |> Stream.map(fn {:ok, probed} -> probed end)
  end

  defp to_row(library_id, file, {:ok, result}, now) do
    %{
      base_row(library_id, file, now)
      | container: result.container,
        duration_ms: result.duration_ms,
        bit_rate: result.bit_rate,
        streams: result.streams,
        chapters: result.chapters,
        tags: result.tags
    }
  end

  defp to_row(library_id, file, {:error, reason}, now),
    do: %{base_row(library_id, file, now) | probe_error: probe_error(reason)}

  # Every column of a media_files row: insert_all needs the same keys in every
  # row, and fills in nothing itself (no timestamps, no defaults).
  defp base_row(library_id, file, now) do
    %{
      library_id: library_id,
      path: file.path,
      size_bytes: file.size,
      mtime: file.mtime,
      container: nil,
      duration_ms: nil,
      bit_rate: nil,
      streams: [],
      chapters: [],
      tags: %{},
      probe_error: nil,
      probe_version: @probe_version,
      probed_at: now,
      added_at: now,
      updated_at: now
    }
  end

  # count: one clause per outcome.
  defp count({:added, _file, {:ok, _}}, scan), do: %{scan | files_added: scan.files_added + 1}

  defp count({:changed, _file, {:ok, _}}, scan),
    do: %{scan | files_updated: scan.files_updated + 1}

  defp count({_kind, _file, {:error, _}}, scan), do: %{scan | files_failed: scan.files_failed + 1}

  defp probe_error({kind, message}) when kind in [:open_failed, :no_stream_info], do: message
  defp probe_error(:probe_crashed), do: "FFmpeg crashed reading this file"
  defp probe_error(:probe_timeout), do: "FFmpeg took over 30 s to read this file"
end

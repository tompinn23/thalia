defmodule Thalia.Scanner.Run do
  alias Thalia.Scanner.Organize
  alias Thalia.Probe
  alias Thalia.Media.MediaFile
  alias Thalia.Media.LibraryRoot
  alias Thalia.Libraries.Scan
  alias Thalia.Media.Library
  alias Thalia.Libraries
  alias Thalia.Repo

  import Ecto.Query

  @probe_version 1

  @video_exts ~w(.mkv .mp4 .m4v .avi .mov .ts .webm)
  @typedoc "A video file on disk"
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
    {on_disk, scan} = walk(library.roots, scan)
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

    Organize.organize(scan.library_id)

    {:ok, scan}
  end

  # Counts files_found as the walk goes. The final count isn't broadcast here:
  # run/1 broadcasts it straight after, with the diff's counts.
  @spec walk([LibraryRoot.t()], Scan.t()) :: {[disk_file()], Scan.t()}
  defp walk(roots, scan) do
    {files, {scan, _last_at}} =
      roots
      |> Stream.flat_map(&walk_dir(&1.path))
      |> Enum.map_reduce({scan, now_ms()}, fn file, {scan, last_at} ->
        scan = %{scan | files_found: scan.files_found + 1}
        {file, {scan, maybe_broadcast(scan, last_at)}}
      end)

    {files, scan}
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
  defp walk_dir(directory) do
    directory
    |> File.ls!()
    |> Stream.flat_map(fn name ->
      path = Path.join(directory, name)
      stat = File.lstat!(path, time: :posix)

      case stat.type do
        :directory ->
          walk_dir(path)

        :regular ->
          if video?(name),
            do: [%{path: path, size: stat.size, mtime: DateTime.from_unix!(stat.mtime)}],
            else: []

        _symlink_or_device ->
          []
      end
    end)
  end

  defp known_files(library_id) do
    from(f in MediaFile, where: f.library_id == ^library_id)
    |> Repo.all()
    |> Map.new(fn it -> {it.path, %{path: it.path, size: it.size_bytes, mtime: it.mtime}} end)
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

  defp same?(a, b) do
    a.size == b.size && a.mtime == b.mtime
  end

  defp video?(name), do: String.downcase(Path.extname(name)) in @video_exts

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
        streams: result.streams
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

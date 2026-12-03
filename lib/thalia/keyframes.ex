defmodule Thalia.Keyframes do
  @moduledoc """
  Where files' main videos have their keyframes: the only places copied video can be cut, so
  a remux's segments (`Thalia.Transcode`). Done by the library scan and stored
  (`Thalia.Media.FileKeyframes`) until the file changes.

  Read from the container's index where it has one (Matroska's Cues:
  `Thalia.Probe.index_keyframes/2`), which reads only the headers and the index. Else from every
  packet of the stream (`Thalia.Probe.keyframes/2`), which goes through the whole file (in MP4
  the demuxer skips other frames without reading them, so it reads only the keyframes).

  The index is the muxer's list, not the packets' keyframe flags ffmpeg cuts at, and may leave
  some out. A remux cut on it checks each segment ffmpeg cuts against it, and on a mismatch
  marks it bad (`distrust/1`): the next read takes the packets.
  """

  import Ecto.Query

  require Logger

  alias Thalia.Media.{FileKeyframes, MediaFile, MediaStream}
  alias Thalia.Probe
  alias Thalia.Repo

  # Files read at once: a read from the packets goes through a whole file, so the disk sets the pace.
  @concurrency 2

  @type read_error ::
          {:open_failed | :no_stream_info | :read_failed, String.t()}
          | :probe_crashed
          | :probe_timeout

  @doc """
  The keyframes of `file`'s stream `stream_index`, in ms of file time: stored, or read now
  and stored. A bad index stored is read again from the packets.
  """
  @spec fetch(MediaFile.t(), non_neg_integer()) ::
          {:ok, FileKeyframes.t()} | {:error, read_error()}
  def fetch(%MediaFile{} = file, stream_index) do
    case Repo.get_by(FileKeyframes, file_id: file.id, stream_index: stream_index) do
      %FileKeyframes{source: source} = stored
      when stored.size_bytes == file.size_bytes and stored.mtime == file.mtime and
             source in [:index, :packets] ->
        {:ok, stored}

      %FileKeyframes{source: :bad_index} = stored
      when stored.size_bytes == file.size_bytes and stored.mtime == file.mtime ->
        store(file, stream_index, :packets, Probe.keyframes(file.path, stream_index))

      _missing_or_stale ->
        read(file, stream_index)
    end
  end

  @doc """
  Marks keyframes read from the index as not matching the packets, so the next `fetch/2` (or
  scan) reads the packets. Keyframes stored since for another version of the file are left.
  """
  @spec distrust(FileKeyframes.t()) :: :ok
  def distrust(%FileKeyframes{source: :index} = stored) do
    from(k in FileKeyframes,
      where:
        k.file_id == ^stored.file_id and k.stream_index == ^stored.stream_index and
          k.size_bytes == ^stored.size_bytes and k.mtime == ^stored.mtime and k.source == :index
    )
    |> Repo.update_all(set: [source: :bad_index])

    :ok
  end

  @doc """
  Reads and stores the keyframes of every file in the library whose main video has none
  stored for its current version (or a bad index), a couple at a time. Folds
  `on_progress.(done, total, acc)` over the reads, from `(0, total)` and then as each file
  finishes; returns the last `acc`. A file that can't be read is logged and left for the next
  scan.
  """
  @spec read_library(integer(), acc, (non_neg_integer(), non_neg_integer(), acc -> acc)) :: acc
        when acc: term()
  def read_library(library_id, acc, on_progress) do
    pending = pending(library_id)
    total = length(pending)

    pending
    |> Task.async_stream(fn {file, index} -> fetch(file, index) end,
      max_concurrency: @concurrency,
      ordered: false,
      timeout: :infinity
    )
    |> Stream.with_index(1)
    |> Enum.reduce(on_progress.(0, total, acc), fn {{:ok, _result}, done}, acc ->
      on_progress.(done, total, acc)
    end)
  end

  # The library's probed files with a main video and no keyframes stored for this version of
  # it, or only a bad index.
  defp pending(library_id) do
    stored =
      from(k in FileKeyframes,
        join: f in MediaFile,
        on: f.id == k.file_id,
        where:
          f.library_id == ^library_id and k.size_bytes == f.size_bytes and k.mtime == f.mtime and
            k.source != :bad_index,
        select: {k.file_id, k.stream_index}
      )
      |> Repo.all()
      |> MapSet.new()

    from(f in MediaFile,
      where: f.library_id == ^library_id and is_nil(f.probe_error),
      order_by: f.path
    )
    |> Repo.all()
    |> Enum.flat_map(fn file ->
      case MediaStream.main_video(file.streams) do
        nil -> []
        video -> [{file, video.stream_index}]
      end
    end)
    |> Enum.reject(fn {file, index} -> MapSet.member?(stored, {file.id, index}) end)
  end

  # From the index, else (none) from the packets.
  defp read(file, stream_index) do
    case Probe.index_keyframes(file.path, stream_index) do
      {:error, {:no_index, _message}} ->
        store(file, stream_index, :packets, Probe.keyframes(file.path, stream_index))

      result ->
        store(file, stream_index, :index, result)
    end
  end

  defp store(file, stream_index, source, {:ok, %{keyframes_ms: keyframes}}) do
    stored =
      Repo.insert!(
        %FileKeyframes{
          file_id: file.id,
          stream_index: stream_index,
          size_bytes: file.size_bytes,
          mtime: file.mtime,
          keyframes_ms: keyframes,
          source: source
        },
        on_conflict: :replace_all,
        conflict_target: [:file_id, :stream_index]
      )

    {:ok, stored}
  end

  defp store(file, _stream_index, source, {:error, reason} = error) do
    Logger.warning(
      "Couldn't read the keyframes of #{file.path} from its #{source}: #{inspect(reason)}"
    )

    error
  end
end

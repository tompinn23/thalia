defmodule Thalia.Probe.NIF do
  @moduledoc """
  The probe NIF (c_src/thalia_probe.c), built by the Makefile into `priv/native` next to the
  FFmpeg libraries it links against. Use `Thalia.Probe`; this is FFmpeg's raw view.

  The path is loaded in its native form (backslashes on Windows) so Windows looks for the
  FFmpeg DLLs in the NIF's own directory.
  """
  @on_load :load_nif

  def load_nif do
    :code.priv_dir(:thalia)
    |> :filename.join(~c"native/thalia_probe")
    |> :filename.nativename()
    |> :erlang.load_nif(0)
  end

  @doc "libavcodec's version, packed as `major <<< 16 ||| minor <<< 8 ||| micro`."
  def avcodec_version, do: :erlang.nif_error(:not_loaded)

  @doc """
  Opens `path` and returns FFmpeg's fields as they are: `{:ok, %{format: map, streams: [map],
  chapters: [map]}}` or `{:error, {:open_failed | :no_stream_info, message, log}}`. Raises
  `ArgumentError` for a path that isn't a binary, is 4096 bytes or longer, or contains a NUL.
  Runs on a dirty IO scheduler.
  """
  def probe(_path), do: :erlang.nif_error(:not_loaded)

  @doc """
  Reads the keyframes of stream `stream_index` of `path`: `{:ok, %{time_base: {num, den},
  start_time: int | nil, duration: int | nil, pts: [int], log: binary}}` (start_time and
  duration in microseconds, pts in time_base, in file order) or `{:error, {:open_failed |
  :no_stream_info | :read_failed, message, log}}`. Raises `ArgumentError` as `probe/1` does, and
  for a stream the file doesn't have. Reads the whole file; runs on a dirty IO scheduler.
  """
  def keyframes(_path, _stream_index), do: :erlang.nif_error(:not_loaded)

  @doc """
  As `keyframes/2`, but from the container's index (Matroska's Cues) instead of its packets,
  so it reads only the headers and the index. `{:error, {:no_index, message, log}}` for any
  other container, and when the index doesn't list the stream. Runs on a dirty IO scheduler.
  """
  def index_keyframes(_path, _stream_index), do: :erlang.nif_error(:not_loaded)

  @doc """
  The data of stream `stream_index`'s first packet, found through Matroska's Cues: `{:ok,
  %{data: binary, log: binary}}` or `{:error, {:open_failed | :no_index | :no_packet |
  :read_failed, message, log}}` (`:no_index` for any other container, and when the Cues don't
  list the stream). Raises `ArgumentError` as `index_keyframes/2` does. Runs on a dirty IO
  scheduler.
  """
  def first_packet(_path, _stream_index), do: :erlang.nif_error(:not_loaded)
end

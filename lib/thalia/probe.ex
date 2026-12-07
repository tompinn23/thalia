defmodule Thalia.Probe do
  @moduledoc """
  What a media file contains, for `Thalia.Media.MediaFile`: its container, duration, bit rate,
  `Thalia.Media.MediaStream`s, `Thalia.Media.Chapter`s and tags.

  `Thalia.Probe.NIF` returns FFmpeg's own values, run in a separate VM by `Thalia.Probe.Worker`;
  this decides what they mean. FFmpeg uses 0 or -99 for "not known" in many fields, and those
  become nil here.

  Subtitles' `complexity` is left nil: it needs the track's events, not its stream parameters,
  so it's measured when a playback needs it (`Thalia.Subtitles.complexity/3`).
  """

  alias Thalia.Media.{Chapter, MediaStream}
  alias Thalia.Probe.{Matroska, Worker}

  require Logger

  @type result :: %{
          container: String.t(),
          duration_ms: non_neg_integer() | nil,
          bit_rate: pos_integer() | nil,
          streams: [MediaStream.t()],
          chapters: [Chapter.t()],
          tags: %{String.t() => String.t()}
        }

  # AV_PROFILE_UNKNOWN / AV_LEVEL_UNKNOWN in libavcodec/defs.h.
  @unknown -99

  @stream_types %{
    video: :video,
    audio: :audio,
    subtitle: :subtitle,
    data: :data,
    attachment: :attachment
  }

  @doc """
  Probes the file at `path`. FFmpeg's errors carry its message; `:probe_crashed` and
  `:probe_timeout` are from `Thalia.Probe.Worker`.
  """
  @spec probe(String.t()) ::
          {:ok, result()}
          | {:error, {:open_failed | :no_stream_info, String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def probe(path) when is_binary(path) do
    case Worker.probe(Worker, path) do
      {:ok, %{format: format, streams: streams, chapters: chapters, log: log}} ->
        log_ffmpeg(path, log)

        {:ok,
         %{
           container: format.name,
           # The format's start_time and duration are in AV_TIME_BASE units: microseconds.
           duration_ms: format.duration && div(format.duration, 1000),
           bit_rate: positive(format.bit_rate),
           streams: Enum.map(streams, &stream/1),
           chapters: Enum.map(chapters, &chapter/1),
           tags: tags(Map.get(format, :metadata, %{}))
         }}

      {:error, {kind, message, log}} ->
        log_ffmpeg(path, log)
        {:error, {kind, message}}

      {:error, reason} when reason in [:probe_crashed, :probe_timeout] ->
        {:error, reason}
    end
  end

  @doc """
  Where stream `stream_index`'s keyframes are, in ms of file time (what `ffmpeg -ss` means:
  from the file's start time), ascending; and the file's duration. A copied stream can only be
  cut at its keyframes. Reads the whole file.
  """
  @spec keyframes(String.t(), non_neg_integer()) ::
          {:ok, %{keyframes_ms: [non_neg_integer()], duration_ms: non_neg_integer() | nil}}
          | {:error, {:open_failed | :no_stream_info | :read_failed, String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def keyframes(path, stream_index) when is_binary(path),
    do: keyframes_result(path, Worker.keyframes(Worker, path, stream_index))

  @doc """
  As `keyframes/2`, but from the container's index (Matroska's Cues), reading only the headers
  and the index: `{:error, {:no_index, message}}` for a file without one. The index is the
  muxer's list, not the packets' flags ffmpeg cuts at, so it may leave some out.
  """
  @spec index_keyframes(String.t(), non_neg_integer()) ::
          {:ok, %{keyframes_ms: [non_neg_integer()], duration_ms: non_neg_integer() | nil}}
          | {:error, {:open_failed | :no_stream_info | :no_index, String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def index_keyframes(path, stream_index) when is_binary(path) do
    case Matroska.cues?(path) do
      {:ok, true} ->
        keyframes_result(path, Worker.index_keyframes(Worker, path, stream_index))

      {:ok, false} ->
        {:error, {:no_index, "not Matroska with Cues"}}

      {:error, reason} ->
        {:error, {:open_failed, :file.format_error(reason) |> to_string()}}
    end
  end

  @doc """
  The size of the picture a PGS (Blu-ray) subtitle stream's pictures are placed on, from the
  first presentation composition segment in its first packet: often 1920x1080 under a 4K
  video. Found through Matroska's Cues, so it reads little: `{:error, {:no_index, message}}`
  for a file without them, and `{:error, {:no_canvas, message}}` when the packet has no such
  segment.
  """
  @spec pgs_canvas(String.t(), non_neg_integer()) ::
          {:ok, {pos_integer(), pos_integer()}}
          | {:error,
             {:open_failed | :no_index | :no_packet | :read_failed | :no_canvas, String.t()}}
          | {:error, :probe_crashed | :probe_timeout}
  def pgs_canvas(path, stream_index) when is_binary(path) do
    with {:ok, true} <- Matroska.cues?(path),
         {:ok, %{data: data, log: log}} <- Worker.first_packet(Worker, path, stream_index) do
      log_ffmpeg(path, log)

      case composition_size(data) do
        nil -> {:error, {:no_canvas, "the first packet has no presentation composition segment"}}
        size -> {:ok, size}
      end
    else
      {:ok, false} ->
        {:error, {:no_index, "not Matroska with Cues"}}

      {:error, {kind, message, log}} ->
        log_ffmpeg(path, log)
        {:error, {kind, message}}

      {:error, reason} when reason in [:probe_crashed, :probe_timeout] ->
        {:error, reason}

      {:error, reason} ->
        {:error, {:open_failed, :file.format_error(reason) |> to_string()}}
    end
  end

  # A PGS packet is segments of type (1 byte), length (2) and data; a presentation composition
  # segment (0x16) starts with the canvas' width and height.
  defp composition_size(<<0x16, length::16, width::16, height::16, _::binary>>)
       when length >= 4 and width > 0 and height > 0,
       do: {width, height}

  defp composition_size(<<_type, length::16, _::binary-size(length), rest::binary>>),
    do: composition_size(rest)

  defp composition_size(_data), do: nil

  defp keyframes_result(path, result) do
    case result do
      {:ok, %{time_base: {num, den}, start_time: start, duration: duration, pts: pts, log: log}} ->
        log_ffmpeg(path, log)
        start_ms = div(start || 0, 1000)

        {:ok,
         %{
           keyframes_ms: pts |> Enum.map(&(div(&1 * num * 1000, den) - start_ms)) |> ascending(),
           duration_ms: duration && div(duration, 1000)
         }}

      {:error, {kind, message, log}} ->
        log_ffmpeg(path, log)
        {:error, {kind, message}}

      {:error, reason} when reason in [:probe_crashed, :probe_timeout] ->
        {:error, reason}
    end
  end

  # Keyframes come in file order, which a reordered or broken stream can make go back; only
  # those after the last are kept, and none before the start.
  defp ascending(times) do
    times
    |> Enum.reduce([], fn
      ms, [last | _] = kept when ms <= last -> kept
      ms, kept when ms < 0 -> kept
      ms, kept -> [ms | kept]
    end)
    |> Enum.reverse()
  end

  defp log_ffmpeg(_path, nil), do: :ok
  defp log_ffmpeg(path, log), do: Logger.debug(fn -> "FFmpeg on #{path}:\n#{log}" end, path: path)

  # Tag names differ in case by format (Vorbis comments are often "ARTIST"): lower case here.
  # Blank values are left out; a name repeated in other cases keeps its first value.
  defp tags(metadata) do
    metadata
    |> Enum.sort()
    |> Enum.reduce(%{}, fn {name, value}, acc ->
      case String.trim(value) do
        "" -> acc
        value -> Map.put_new(acc, String.downcase(name), value)
      end
    end)
  end

  defp chapter(%{time_base: {num, den}, start: start, end: stop, metadata: metadata}) do
    %Chapter{
      start_ms: div(start * num * 1000, den),
      end_ms: div(stop * num * 1000, den),
      title: Map.get(metadata, "title")
    }
  end

  defp stream(%{index: index, type: type, metadata: metadata, disposition: disposition} = raw) do
    %MediaStream{
      stream_index: index,
      type: Map.get(@stream_types, type, :unknown),
      codec: raw.codec,
      profile: raw.profile,
      language: language(metadata),
      title: Map.get(metadata, "title"),
      default: :default in disposition,
      forced: :forced in disposition,
      attached_pic: :attached_pic in disposition,
      bit_rate: positive(raw.bit_rate)
    }
    |> Map.merge(type_fields(type, raw))
  end

  defp type_fields(:video, raw) do
    %{
      width: positive(raw.width),
      height: positive(raw.height),
      frame_rate: frame_rate(raw.avg_frame_rate) || frame_rate(raw.r_frame_rate),
      dynamic_range: dynamic_range(raw.color_trc, raw.side_data[:dovi]),
      bit_depth: positive(raw.bits_per_raw_sample) || raw.pix_fmt_depth,
      level: if(raw.level == @unknown, do: nil, else: raw.level),
      field_order: raw.field_order
    }
  end

  defp type_fields(:audio, raw) do
    %{
      channels: positive(raw.channels),
      channel_layout: raw.channel_layout,
      sample_rate: positive(raw.sample_rate)
    }
  end

  defp type_fields(_type, _raw), do: %{}

  @doc """
  How a video's brightness range is encoded, from its transfer characteristic and Dolby Vision
  record. The `:dolby_vision_*` values say what the base layer falls back to on a player without
  Dolby Vision; plain `:dolby_vision` (profile 5) has none, so it must be transcoded there.
  HDR10+ isn't detected: its metadata is per frame, in the bitstream.
  """
  @spec dynamic_range(String.t() | nil, %{dv_bl_signal_compatibility_id: non_neg_integer()} | nil) ::
          MediaStream.dynamic_range()
  def dynamic_range(color_trc, nil), do: transfer_range(color_trc)

  # dv_bl_signal_compatibility_id, from the Dolby Vision streams spec.
  def dynamic_range(color_trc, %{dv_bl_signal_compatibility_id: id}) do
    case {id, transfer_range(color_trc)} do
      {0, _} -> :dolby_vision
      {id, _} when id in [1, 6] -> :dolby_vision_hdr10
      {2, _} -> :dolby_vision_sdr
      {4, _} -> :dolby_vision_hlg
      {_, :hdr10} -> :dolby_vision_hdr10
      {_, :hlg} -> :dolby_vision_hlg
      {_, :sdr} -> :dolby_vision
    end
  end

  defp transfer_range("smpte2084"), do: :hdr10
  defp transfer_range("arib-std-b67"), do: :hlg
  defp transfer_range(_color_trc), do: :sdr

  # ISO 639-2 "und" is a tag saying the language isn't known.
  defp language(%{"language" => "und"}), do: nil
  defp language(metadata), do: Map.get(metadata, "language")

  defp frame_rate({num, den}) when num > 0 and den > 0, do: num / den
  defp frame_rate(_rate), do: nil

  defp positive(value) when value > 0, do: value
  defp positive(_value), do: nil
end

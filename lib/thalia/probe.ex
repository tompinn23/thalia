defmodule Thalia.Probe do
  @moduledoc """
  What a media file contains, for `Thalia.Media.MediaFile`: its container, duration, bit rate and
  `Thalia.Media.MediaStream`s.

  `Thalia.Probe.NIF` returns FFmpeg's own values, run in a separate VM by `Thalia.Probe.Worker`;
  this decides what they mean. FFmpeg uses 0 or -99 for "not known" in many fields, and those
  become nil here.

  Not done yet: `complexity` of ASS/SSA subtitles (always nil), which needs the track's styles
  and events rather than its stream parameters.
  """

  alias Thalia.Media.MediaStream
  alias Thalia.Probe.Worker

  require Logger

  @type result :: %{
          container: String.t(),
          duration_ms: non_neg_integer() | nil,
          bit_rate: pos_integer() | nil,
          streams: [MediaStream.t()]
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
      {:ok, %{format: format, streams: streams, log: log}} ->
        log_ffmpeg(path, log)

        {:ok,
         %{
           container: format.name,
           # The format's start_time and duration are in AV_TIME_BASE units: microseconds.
           duration_ms: format.duration && div(format.duration, 1000),
           bit_rate: positive(format.bit_rate),
           streams: Enum.map(streams, &stream/1)
         }}

      {:error, {kind, message, log}} ->
        log_ffmpeg(path, log)
        {:error, {kind, message}}

      {:error, reason} when reason in [:probe_crashed, :probe_timeout] ->
        {:error, reason}
    end
  end

  defp log_ffmpeg(_path, nil), do: :ok
  defp log_ffmpeg(path, log), do: Logger.debug(fn -> "FFmpeg on #{path}:\n#{log}" end, path: path)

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

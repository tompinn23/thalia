defmodule Thalia.Transcode.Playlist do
  @moduledoc """
  A session's HLS playlists. The media playlist lists every segment up front as VOD, though
  ffmpeg writes them only as it gets to them; it comes from the same boundaries every run is
  cut on (`Thalia.Transcode.Segmenting`), so it agrees with whichever run wrote a segment. The
  master playlist names the one variant, so a player knows its codecs, size and range before
  fetching any of it.
  """

  alias Thalia.Media.{MediaFile, MediaStream}
  alias Thalia.Transcode.{Plan, Segmenting}

  # Average to peak: a film's bitrate swings well above its average in busy scenes.
  @peak 1.2
  @unknown_audio_bitrate 256_000

  @doc "The master playlist: the one variant a run of `plan` streams, naming `media_uri`."
  @spec master(Plan.t(), MediaFile.t(), String.t()) :: String.t()
  def master(%Plan{} = plan, %MediaFile{} = file, media_uri) do
    "#EXTM3U\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-STREAM-INF:#{attributes(plan, file)}\n#{media_uri}\n"
  end

  @doc """
  The media playlist. `starts` are each playlist segment's start in ms, the first at 0;
  `duration_ms` ends the last. Segment n is `<n>.m4s` or `<n>.ts`, next to the playlist.
  `start_ms` is where playback starts, which the playlist says so a player starts there.
  `query` goes after every URI it lists: "" or `?t=<token>`. A player resolves each URI
  against the playlist's URL, which drops the playlist's own query, but keeps one in the URI.
  """
  @spec media([non_neg_integer()], pos_integer(), :fmp4 | :ts, non_neg_integer(), String.t()) ::
          String.t()
  def media([0 | _] = starts, duration_ms, segments, start_ms, query) do
    lengths =
      starts
      |> Enum.zip(tl(starts) ++ [duration_ms])
      |> Enum.map(fn {from, to} -> to - from end)

    if Enum.any?(lengths, &(&1 <= 0)),
      do: raise(ArgumentError, "empty segment: #{inspect(starts)} ending at #{duration_ms} ms")

    # A whole number of seconds that no segment's duration, rounded, exceeds.
    target = div(Enum.max(lengths) + 999, 1000)

    header = [
      "#EXTM3U",
      # 7 for fMP4 media segments with EXT-X-MAP; 3 is all MPEG-TS needs
      "#EXT-X-VERSION:#{if segments == :fmp4, do: 7, else: 3}",
      "#EXT-X-TARGETDURATION:#{target}",
      "#EXT-X-MEDIA-SEQUENCE:0",
      "#EXT-X-PLAYLIST-TYPE:VOD",
      # every segment starts on a keyframe, whichever run wrote it
      "#EXT-X-INDEPENDENT-SEGMENTS"
    ]

    start =
      if start_ms > 0, do: ["#EXT-X-START:TIME-OFFSET=#{secs(start_ms)},PRECISE=YES"], else: []

    map =
      if segments == :fmp4,
        do: [~s(#EXT-X-MAP:URI="#{Segmenting.init_segment()}#{query}")],
        else: []

    entries =
      lengths
      |> Enum.with_index()
      |> Enum.flat_map(fn {length, n} ->
        ["#EXTINF:#{secs(length)},", Segmenting.segment_name(n, segments) <> query]
      end)

    Enum.join(header ++ start ++ map ++ entries ++ ["#EXT-X-ENDLIST"], "\n") <> "\n"
  end

  # EXT-X-STREAM-INF's attributes, in the order the spec lists them.
  defp attributes(plan, file) do
    video_source = stream(plan.video, file)
    audio_source = stream(plan.audio, file)

    bandwidth =
      round(
        (audio_bitrate(plan.audio, audio_source) + video_bitrate(plan.video, video_source, file)) *
          @peak
      )

    codecs =
      case {video_codec(plan.video), audio_codec(plan.audio, audio_source)} do
        {:unknown, _audio} -> nil
        {_video, :unknown} -> nil
        {video, audio} -> [video, audio] |> Enum.filter(& &1) |> Enum.join(",")
      end

    {width, height} = size(plan.video, video_source)

    [
      "BANDWIDTH=#{bandwidth}",
      codecs && ~s(CODECS="#{codecs}"),
      width && height && "RESOLUTION=#{width}x#{height}",
      video_source && video_source.frame_rate &&
        "FRAME-RATE=#{:erlang.float_to_binary(video_source.frame_rate / 1, decimals: 3)}",
      video_source && "VIDEO-RANGE=#{video_range(plan.video, video_source)}"
    ]
    |> Enum.filter(& &1)
    |> Enum.join(",")
  end

  defp stream(nil, _file), do: nil
  defp stream({:copy, index}, file), do: Enum.find(file.streams, &(&1.stream_index == index))
  defp stream(%{stream: index}, file), do: Enum.find(file.streams, &(&1.stream_index == index))

  defp size(nil, _source), do: {nil, nil}

  defp size(%{steps: steps}, source) do
    case Enum.find(steps, &match?({:scale, _, _}, &1)) do
      {:scale, width, height} -> {width, height}
      nil -> {source.width, source.height}
    end
  end

  defp size({:copy, _index}, source), do: {source.width, source.height}

  defp video_range(%{steps: steps}, %MediaStream{dynamic_range: range}),
    do: if(:tone_map in steps, do: "SDR", else: source_range(range))

  defp video_range({:copy, _index}, %MediaStream{dynamic_range: range}), do: source_range(range)

  defp source_range(range) when range in [:hdr10, :dolby_vision, :dolby_vision_hdr10], do: "PQ"
  defp source_range(range) when range in [:hlg, :dolby_vision_hlg], do: "HLG"
  defp source_range(_range), do: "SDR"

  # RFC 6381 codec strings, as HLS uses them. Encoded H.264 is High profile and HEVC Main or
  # Main 10, at the level the encoder is held to. :unknown when it can't be stated exactly
  # (copied video: the source's level isn't known; AV1, VP9), as a wrong one is worse than none.
  defp video_codec(nil), do: nil

  defp video_codec(%{codec: "h264", level: level}) when is_integer(level) do
    hex = level |> Integer.to_string(16) |> String.downcase() |> String.pad_leading(2, "0")
    "avc1.6400" <> hex
  end

  # Profile, its compatibility flags, tier L(ow) with level_idc, then the constraint flags:
  # 0x90 (progressive, frame only) is what x265 writes and FFmpeg reads back.
  defp video_codec(%{codec: "hevc", level: level, bit_depth: depth}) when is_integer(level),
    do: "#{if depth == 10, do: "hvc1.2.4.L", else: "hvc1.1.6.L"}#{level * 3}.90"

  defp video_codec(_video), do: :unknown

  defp audio_codec(nil, _source), do: nil

  defp audio_codec(audio, source) do
    {codec, profile} =
      case audio do
        # FFmpeg's aac encoder writes AAC-LC; a copy is whatever profile the source has.
        {:copy, _index} -> {source.codec, source.profile}
        %{codec: codec} -> {codec, "LC"}
      end

    case {codec, profile} do
      {"aac", "LC"} -> "mp4a.40.2"
      {"aac", "HE-AAC"} -> "mp4a.40.5"
      {"aac", "HE-AACv2"} -> "mp4a.40.29"
      {"ac3", _} -> "ac-3"
      {"eac3", _} -> "ec-3"
      {"opus", _} -> "Opus"
      {"flac", _} -> "fLaC"
      {"mp3", _} -> "mp4a.40.34"
      _other -> :unknown
    end
  end

  # The cap when there is one; else what the source has, or an estimate from the picture.
  defp video_bitrate(nil, _source, _file), do: 0

  defp video_bitrate({:copy, _index}, source, file),
    do: source.bit_rate || file.bit_rate || estimate(source.codec, source)

  defp video_bitrate(%{bitrate: bitrate}, _source, _file) when is_integer(bitrate), do: bitrate

  defp video_bitrate(%{codec: codec} = video, source, _file) do
    {width, height} = size(video, source)
    estimate = estimate(codec, %{source | width: width, height: height})
    if source.bit_rate, do: min(estimate, source.bit_rate), else: estimate
  end

  # Bits per pixel each codec takes at the quality the encoders are set to.
  defp estimate(codec, source) do
    bits_per_pixel =
      case codec do
        c when c in ["hevc", "vp9"] -> 0.06
        "av1" -> 0.05
        _other -> 0.1
      end

    fps = if source.frame_rate && source.frame_rate > 0, do: source.frame_rate, else: 30
    round((source.width || 1920) * (source.height || 1080) * fps * bits_per_pixel)
  end

  defp audio_bitrate(nil, _source), do: 0
  defp audio_bitrate({:copy, _index}, source), do: source.bit_rate || @unknown_audio_bitrate
  # Lossless: about FLAC stereo.
  defp audio_bitrate(%{bitrate: 0}, _source), do: 1_000_000
  defp audio_bitrate(%{bitrate: bitrate}, _source), do: bitrate

  defp secs(ms), do: :erlang.float_to_binary(ms / 1000, decimals: 3)
end

defmodule Thalia.Playback.Decider do
  @moduledoc """
  Decides how a device plays an item: direct play if it opens one of the item's
  files as stored, else remux (copy the streams into HLS segments), else
  transcode the streams it can't take. The answer is a `Thalia.Playback.Decision`.

  Pure: the files, the request, the user's preferences and what the server can
  encode all come in as arguments.

  Tracks the request leaves out come from `Thalia.Playback.TrackPicker`; the
  audio falls back to the file's default. Subtitles the device lists in its
  codecs are served as they are; otherwise the device's `subtitles` policy says
  whether text tracks may be converted and which tracks may be burned in. Text
  subtitles are burned in only at the `burn_text` complexity or above, which
  only ASS/SSA tracks have measured.
  """

  alias Thalia.Media.{Device, MediaFile, MediaStream, PlaybackRequest}
  alias Thalia.Playback.{Decision, Subtitle, Track, TrackPicker}
  alias Thalia.Preferences

  @typedoc """
  What the server can do: `encoders` are the codecs it can encode to (FFmpeg
  names); `burns_text` whether it can paint text subtitles into the video.
  """
  @type capabilities :: %{encoders: MapSet.t(String.t()), burns_text: boolean()}

  # Text subtitle codecs; everything else (PGS, VobSub, DVB) is pictures.
  @text_subtitles ~w(subrip ass ssa webvtt mov_text text microdvd subviewer sami realtext mpl2)
  # What text subtitles are converted to, in order of preference.
  @text_targets ~w(webvtt subrip ass)
  @video_targets ~w(h264 hevc av1 vp9)
  @audio_targets ~w(aac opus mp3 ac3 eac3 flac)
  # Codecs MPEG-TS segments can carry; anything else needs fMP4.
  @ts_codecs ~w(h264 aac mp3 ac3 eac3)
  @cost %{direct: 0, remux: 1, transcode: 2, unplayable: 3}

  # Codec limits a transcode's target keeps; the rest only matter for deciding.
  @target_limits ~w(maxWidth maxHeight maxLevel maxBitDepth dynamicRange maxChannels maxBitrate)

  @doc "Whether a subtitle codec is text (served as a file, converted) rather than pictures."
  @spec text_subtitle?(String.t() | nil) :: boolean()
  def text_subtitle?(codec), do: codec in @text_subtitles

  @doc """
  The cheapest way to play one of `files` (the first on a tie), or the
  requested one.

  `{:error, :not_found}` when there are no files, the requested file isn't one
  of them, or a requested audio or subtitle stream isn't in a file.
  """
  @spec decide([MediaFile.t()], PlaybackRequest.t(), Preferences.playback(), capabilities()) ::
          {:ok, Decision.t()} | {:error, :not_found}
  def decide(files, %PlaybackRequest{file_id: nil} = request, prefs, capabilities),
    do: cheapest(files, request, prefs, capabilities)

  def decide(files, %PlaybackRequest{file_id: file_id} = request, prefs, capabilities),
    do: files |> Enum.filter(&(&1.id == file_id)) |> cheapest(request, prefs, capabilities)

  defp cheapest([], _request, _prefs, _capabilities), do: {:error, :not_found}

  defp cheapest(files, request, prefs, capabilities) do
    results = Enum.map(files, &decide_file(&1, request, prefs, capabilities))

    case Enum.find(results, &match?({:error, _reason}, &1)) do
      nil -> {:ok, results |> Enum.map(fn {:ok, d} -> d end) |> Enum.min_by(&@cost[&1.method])}
      error -> error
    end
  end

  defp decide_file(%MediaFile{} = file, request, prefs, capabilities) do
    with {:ok, audio} <- audio(file.streams, request.audio_stream, prefs),
         {:ok, subtitle} <- subtitle(file.streams, request.subtitle_stream, audio, prefs) do
      video = MediaStream.main_video(file.streams)

      context = %{
        device: request.device,
        capabilities: capabilities,
        file: file,
        request: request
      }

      {:ok, decide_tracks(context, video, audio, subtitle)}
    end
  end

  defp decide_tracks(context, video, audio, subtitle) do
    %{device: device, file: file, request: request} = context
    video_reasons = unsupported(device, video)
    audio_reasons = unsupported(device, audio)
    bitrate_reasons = over_bitrate(file.bit_rate, request.max_bitrate)
    # Too much bitrate is the video's problem, or the audio's in a file without video.
    {video_ok, audio_ok} =
      cond do
        bitrate_reasons == [] -> {video_reasons == [], audio_reasons == []}
        video -> {false, audio_reasons == []}
        true -> {true, false}
      end

    {sub, sub_reasons} = deliver_subtitle(context, subtitle, video != nil)
    video_ok = video_ok and not match?(%Subtitle{delivery: :burn}, sub)
    reasons = video_reasons ++ audio_reasons ++ bitrate_reasons ++ sub_reasons
    container = container(file)
    codecs = for s <- [video, audio], s, do: s.codec

    cond do
      video_ok and audio_ok and direct_play?(device, container, codecs) ->
        %Decision{
          method: :direct,
          file_id: file.id,
          container: container,
          video: copied(video),
          audio: copied(audio),
          subtitle: sub,
          max_bitrate: request.max_bitrate,
          reasons: reasons
        }

      video_ok and audio_ok ->
        name = container || file.container || "an unknown container"
        not_direct = "#{name} with #{Enum.join(codecs, " + ")} is not a direct play option"
        stream(context, {video, true}, {audio, true}, sub, reasons ++ [not_direct])

      true ->
        stream(context, {video, video_ok}, {audio, audio_ok}, sub, reasons)
    end
  end

  # Remux or transcode into HLS: copy what the segments can carry, transcode the rest.
  defp stream(context, {video, video_ok}, {audio, audio_ok}, sub, reasons) do
    %{device: device, file: file, request: request} = context

    unplayable = %Decision{
      method: :unplayable,
      file_id: file.id,
      subtitle: sub,
      max_bitrate: request.max_bitrate
    }

    case device.streaming do
      streaming when streaming == nil or streaming.segments == [] ->
        %{unplayable | reasons: reasons ++ ["the device does not accept streaming"]}

      streaming ->
        {v, v_reasons} = stream_track(context, video, video_ok, @video_targets)
        {a, a_reasons} = stream_track(context, audio, audio_ok, @audio_targets)
        reasons = reasons ++ v_reasons ++ a_reasons

        if (video && !v) || (audio && !a) do
          %{unplayable | video: v, audio: a, reasons: reasons}
        else
          # Converting only the audio next to copied video is cheap, so it's still a remux.
          reencode = if v, do: not v.copy, else: a != nil and not a.copy
          segments = if :fmp4 in streaming.segments, do: :fmp4, else: :ts

          %{
            unplayable
            | method: if(reencode, do: :transcode, else: :remux),
              container: segments,
              video: v,
              audio: a,
              reasons: reasons
          }
        end
    end
  end

  # Copied if the device takes the stream as it is, in segments it accepts; else
  # encoded to the first codec it takes that the server can encode.
  defp stream_track(_context, nil, _ok, _targets), do: {nil, []}

  defp stream_track(context, %MediaStream{} = s, ok, targets) do
    %{device: device, capabilities: capabilities} = context
    streaming = device.streaming

    if ok and s.codec in streaming.codecs and carries?(streaming, s.codec) do
      {copied(s), []}
    else
      not_accepted = if ok, do: ["#{s.type} #{s.codec} is not accepted when streaming"], else: []

      target =
        Enum.find(streaming.codecs, fn codec ->
          codec in targets and MapSet.member?(capabilities.encoders, codec) and
            carries?(streaming, codec)
        end)

      case target do
        nil ->
          {nil,
           not_accepted ++ ["no #{s.type} codec the device accepts that the server can encode"]}

        codec ->
          limits = Map.take(Map.fetch!(device.codecs, codec), @target_limits)

          {%Track{stream_index: s.stream_index, codec: codec, copy: false, target: limits},
           not_accepted}
      end
    end
  end

  defp carries?(%Device.Streaming{segments: segments}, codec),
    do: :fmp4 in segments or (:ts in segments and codec in @ts_codecs)

  defp deliver_subtitle(_context, nil, _has_video), do: {nil, []}

  defp deliver_subtitle(context, %MediaStream{} = s, has_video) do
    %{device: device, capabilities: capabilities} = context
    policy = device.subtitles || %Device.Subtitles{}
    text = text_subtitle?(s.codec)
    burn_text = text and has_video and policy.burn and burns?(policy.burn_text, s.complexity)

    cond do
      Map.has_key?(device.codecs, s.codec) ->
        {delivered(s, :external, s.codec), []}

      burn_text and capabilities.burns_text ->
        {delivered(s, :burn, nil),
         ["subtitle #{s.codec} is #{s.complexity}; burned into the video"]}

      true ->
        cannot_burn =
          if burn_text,
            do: ["subtitle #{s.codec} is #{s.complexity}, but the server cannot burn text in"],
            else: []

        {sub, reasons} = convert_subtitle(device, policy, s, text, has_video)
        {sub, cannot_burn ++ reasons}
    end
  end

  defp convert_subtitle(device, policy, s, text, has_video) do
    target =
      if text and policy.convert, do: Enum.find(@text_targets, &Map.has_key?(device.codecs, &1))

    cond do
      target ->
        {delivered(s, :convert, target), []}

      not text and has_video and policy.burn ->
        {delivered(s, :burn, nil), ["subtitle #{s.codec} is burned into the video"]}

      true ->
        {delivered(s, :none, nil),
         ["subtitle #{s.codec} cannot be shown on this device; playing without it"]}
    end
  end

  defp delivered(s, delivery, codec),
    do: %Subtitle{stream_index: s.stream_index, delivery: delivery, codec: codec}

  # Whether a text track this complex is burned in; an unmeasured one never is.
  defp burns?(_burn_text, nil), do: false
  defp burns?(:none, _complexity), do: false
  defp burns?(:typeset, complexity), do: complexity == :typeset
  defp burns?(:styled, complexity), do: complexity != :plain
  defp burns?(:all, _complexity), do: true

  # Why the device can't decode the stream as it is; [] when it can (or there's no stream).
  defp unsupported(_device, nil), do: []

  defp unsupported(device, %MediaStream{} = s) do
    what = "#{s.type} #{s.codec}"

    case Map.fetch(device.codecs, s.codec) do
      :error -> ["#{what} is not supported"]
      {:ok, limits} -> Enum.reject(limit_reasons(what, s, limits), &is_nil/1)
    end
  end

  defp limit_reasons(what, s, limits) do
    [
      profile_reason(what, s.profile, limits["profiles"]),
      if(over?(s.bit_rate, limits["maxBitrate"]),
        do: "#{what} bitrate #{mbps(s.bit_rate)} is over #{mbps(limits["maxBitrate"])}"
      )
    ] ++ type_reasons(what, s, limits)
  end

  defp type_reasons(what, %MediaStream{type: :video} = s, limits) do
    [
      over(what, "level", s.level, limits["maxLevel"]),
      if(limits["interlaced"] == false and s.field_order not in [nil, :progressive],
        do: "#{what} is interlaced (#{s.field_order})"
      ),
      over(what, "bit depth", s.bit_depth, limits["maxBitDepth"]),
      over(what, "width", s.width, limits["maxWidth"]),
      over(what, "height", s.height, limits["maxHeight"]),
      if(limits["maxFrameRate"] && s.frame_rate && s.frame_rate > limits["maxFrameRate"] * 1.001,
        do: "#{what} frame rate #{s.frame_rate} is over #{limits["maxFrameRate"]}"
      ),
      if(
        limits["dynamicRange"] && s.dynamic_range &&
          !shows?(limits["dynamicRange"], s.dynamic_range),
        do: "#{what} #{s.dynamic_range} cannot be displayed"
      )
    ]
  end

  defp type_reasons(what, %MediaStream{type: :audio} = s, limits) do
    [
      over(what, "channels", s.channels, limits["maxChannels"]),
      over(what, "sample rate", s.sample_rate, limits["maxSampleRate"])
    ]
  end

  defp type_reasons(_what, _stream, _limits), do: []

  defp profile_reason(_what, nil, _profiles), do: nil
  defp profile_reason(_what, _profile, nil), do: nil

  defp profile_reason(what, profile, profiles) do
    wanted = Enum.map(profiles, &(&1 |> String.trim() |> String.downcase()))
    if String.downcase(profile) not in wanted, do: "#{what} profile #{profile} is not supported"
  end

  defp over(what, property, value, max),
    do: if(over?(value, max), do: "#{what} #{property} #{value} is over #{max}")

  defp over?(value, max), do: value != nil and max != nil and value > max

  @doc """
  Whether a device that displays `displayable` (its `dynamicRange` limit, named as the API
  does: HDR10, SDR ...) shows a stream of this range. Dolby Vision with a fallback base layer
  also shows on a device that displays the base layer's range.
  """
  @spec shows?([String.t()], MediaStream.dynamic_range()) :: boolean()
  def shows?(displayable, range) do
    names = Enum.map(displayable, &String.downcase/1)
    Atom.to_string(range) in names or base_layer(range) in names
  end

  defp base_layer(:dolby_vision_hdr10), do: "hdr10"
  defp base_layer(:dolby_vision_hlg), do: "hlg"
  defp base_layer(:dolby_vision_sdr), do: "sdr"
  defp base_layer(_range), do: nil

  defp over_bitrate(bit_rate, max) do
    if over?(bit_rate, max),
      do: ["bitrate #{mbps(bit_rate)} is over the #{mbps(max)} allowed"],
      else: []
  end

  defp direct_play?(device, container, codecs) do
    Enum.any?(device.direct_play, fn option ->
      option.container == container and Enum.all?(codecs, &(&1 in option.codecs))
    end)
  end

  # FFmpeg's demuxer name to the container a device knows; the matroska and mp4
  # families are told apart by extension. Nil for one no device plays directly.
  defp container(%MediaFile{container: name, path: path}) do
    extension = path |> Path.extname() |> String.downcase()

    case name do
      "matroska,webm" -> if extension == ".webm", do: :webm, else: :mkv
      "mov,mp4,m4a,3gp,3g2,mj2" -> if extension == ".mov", do: :mov, else: :mp4
      "mpegts" -> :ts
      "avi" -> :avi
      _other -> nil
    end
  end

  # The requested audio stream, else the preferred language's, else the file's default.
  defp audio(streams, nil, prefs),
    do: {:ok, TrackPicker.audio(streams, prefs) || default_of_type(streams, :audio)}

  defp audio(streams, index, _prefs), do: by_index(streams, index, :audio)

  defp subtitle(streams, nil, audio, prefs),
    do: {:ok, TrackPicker.subtitle(streams, audio, prefs)}

  defp subtitle(_streams, -1, _audio, _prefs), do: {:ok, nil}
  defp subtitle(streams, index, _audio, _prefs), do: by_index(streams, index, :subtitle)

  defp by_index(streams, index, type) do
    case Enum.find(streams, &(&1.stream_index == index and &1.type == type)) do
      nil -> {:error, :not_found}
      stream -> {:ok, stream}
    end
  end

  defp default_of_type(streams, type),
    do: streams |> Enum.filter(&(&1.type == type)) |> TrackPicker.default_or_first()

  defp copied(nil), do: nil
  defp copied(s), do: %Track{stream_index: s.stream_index, codec: s.codec, copy: true}

  defp mbps(bits_per_second),
    do: :erlang.float_to_binary(bits_per_second / 1_000_000, decimals: 1) <> " Mb/s"
end

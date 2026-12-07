defmodule Thalia.Transcode.Plan do
  @moduledoc """
  What one ffmpeg run of an HLS session does, and its arguments. `Thalia.Playback.Decider`
  says *what* the device gets; this says *how*: which filters, what bit depth, bitrate and
  level. Pure: the same inputs always give the same command.

  Encoders are the ones `Thalia.Transcode.Capabilities` found working, a GPU's when one does.
  Video is decoded on that GPU when it decodes the source's format, and its frames stay there
  through the filters the build has for it (scaling, deinterlacing); anything else downloads
  them once. Tone mapping is on the GPU where a tone mapper works
  (`Thalia.Transcode.Capabilities`): Quick Sync's own on Quick Sync frames, else libplacebo on
  Vulkan (from system memory: there's no GPU-to-Vulkan interop here), else zscale on the CPU.
  Picture subtitles are overlaid from the input: on the GPU the frames are on (Quick Sync's or
  VAAPI's overlay, which also scales the subtitle up to the frame), when the subtitle's canvas
  size is known so ffmpeg can be told it before the first picture; else in system memory, which
  downloads the frames. Text subtitles are painted by libass, in system memory, from their ASS
  file, which `Thalia.Subtitles.burn_files/3` extracted beforehand.

  Video steps, in order: deinterlace (HLS players expect whole frames), scale (tone mapping
  and overlaying 4K cost 4x 1080p), tone map, then burn the subtitle in (tone mapping it would
  dim it). A picture subtitle is scaled to the frame first: its canvas is often smaller (1080p
  on 4K discs).
  """

  alias Thalia.Media.{MediaFile, MediaStream}
  alias Thalia.Playback.{Decider, Decision, Track}
  alias Thalia.Transcode.{Capabilities, CodecLevels, HwDevice, Segmenting}

  @type step ::
          :deinterlace
          | :tone_map
          | {:overlay, overlay()}
          | {:burn_text, burn_text()}
          | {:scale, pos_integer(), pos_integer()}

  @typedoc "A text subtitle to paint in: its ASS file, and the folder of the fonts it uses (or nil)."
  @type burn_text :: %{ass: String.t(), fonts: String.t() | nil}

  @typedoc """
  A picture subtitle to overlay: its stream, the size of the canvas its pictures are placed on
  (nil when not known), and the frame's size, which it's scaled to.
  """
  @type overlay :: %{
          stream: non_neg_integer(),
          canvas: {pos_integer(), pos_integer()} | nil,
          width: pos_integer(),
          height: pos_integer()
        }

  @typedoc """
  An encoded video track. `source_codec` and `source_depth` are what the decoder reads and
  outputs; `decode_on` is the GPU it decodes on, keeping the frames there, nil for software.
  `bitrate` is a cap in bits/s, nil for a fixed quality; `level` is in tenths (41 is 4.1), for
  H.264 and HEVC: what the encoder is held to and the master playlist declares.
  """
  @type encode_video :: %{
          stream: non_neg_integer(),
          codec: String.t(),
          encoder: Capabilities.encoder(),
          source_codec: String.t(),
          source_depth: pos_integer(),
          decode_on: HwDevice.t() | nil,
          steps: [step()],
          bit_depth: 8 | 10,
          bitrate: pos_integer() | nil,
          level: pos_integer() | nil
        }

  @typedoc "An encoded audio track. `bitrate` is 0 for a lossless codec, which takes none."
  @type encode_audio :: %{
          stream: non_neg_integer(),
          codec: String.t(),
          encoder: Capabilities.encoder(),
          channels: pos_integer(),
          bitrate: non_neg_integer()
        }

  @type t :: %__MODULE__{
          input: String.t(),
          seek_ms: non_neg_integer(),
          start_segment: non_neg_integer(),
          video: {:copy, non_neg_integer()} | encode_video() | nil,
          copy_tag: String.t() | nil,
          audio: {:copy, non_neg_integer()} | encode_audio() | nil,
          segments: :fmp4 | :ts,
          dir: String.t(),
          burst_seconds: pos_integer(),
          capabilities: Capabilities.t()
        }

  @enforce_keys [
    :input,
    :seek_ms,
    :start_segment,
    :video,
    :copy_tag,
    :audio,
    :segments,
    :dir,
    :burst_seconds,
    :capabilities
  ]
  defstruct @enforce_keys

  # Most an encoder can carry; fewer than the source downmixes.
  @max_channels %{"mp3" => 2, "ac3" => 6}
  # Below this a cap makes video unwatchable; better over the cap than that.
  @min_video_bitrate 300_000
  # Copied audio of unknown bitrate is budgeted as this.
  @unknown_audio_bitrate 256_000
  # Heights a stream is stepped down through to fit a level, largest first.
  @heights [2160, 1440, 1080, 720, 576, 480, 360, 240]
  # A run's head start: a remux, at disk speed and costing little, gets a longer one. After the
  # burst it reads at real time, and up to 4x to catch up after falling behind, so it stays a
  # steady distance ahead instead of racing to the end and being stopped.
  @transcode_burst_seconds 30
  @remux_burst_seconds 120

  @tone_map "zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709," <>
              "tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv"

  @doc "The head start a run of this method gets, in seconds: how far ahead of the player it reads at full speed."
  @spec burst_seconds(:remux | :transcode) :: pos_integer()
  def burst_seconds(:remux), do: @remux_burst_seconds
  def burst_seconds(:transcode), do: @transcode_burst_seconds

  @doc """
  One line for the log: each track's source, encoder and filter steps, and the segment format.
  """
  @spec describe(t()) :: String.t()
  def describe(%__MODULE__{} = plan) do
    "video #{describe_video(plan.video, plan.copy_tag)}, " <>
      "audio #{describe_audio(plan.audio)}, #{plan.segments} segments"
  end

  defp describe_video(nil, _tag), do: "none"
  defp describe_video({:copy, index}, nil), do: "#{index} copied"
  defp describe_video({:copy, index}, tag), do: "#{index} copied, tagged #{tag}"

  defp describe_video(%{} = v, _tag) do
    steps = Enum.map_join(v.steps, " > ", &describe_step/1)

    "#{v.stream} #{v.source_codec} #{v.source_depth}-bit decoded on #{v.decode_on || "CPU"} > " <>
      "#{if steps == "", do: "", else: steps <> " > "}" <>
      "#{v.encoder.name} (#{v.codec} #{v.bit_depth}-bit, " <>
      "#{if v.bitrate, do: "#{div(v.bitrate, 1000)} kb/s", else: "constant quality"}" <>
      "#{v.level && ", level #{v.level}"})"
  end

  defp describe_step(:deinterlace), do: "deinterlace"
  defp describe_step(:tone_map), do: "tone map"
  defp describe_step({:overlay, %{stream: index}}), do: "burn picture subtitle #{index}"
  defp describe_step({:burn_text, %{ass: ass}}), do: "burn text subtitle #{Path.basename(ass)}"
  defp describe_step({:scale, w, h}), do: "scale #{w}x#{h}"

  defp describe_audio(nil), do: "none"
  defp describe_audio({:copy, index}), do: "#{index} copied"

  defp describe_audio(%{} = a),
    do:
      "#{a.stream} > #{a.encoder.name} (#{a.channels} ch" <>
        "#{if a.bitrate > 0, do: ", #{div(a.bitrate, 1000)} kb/s", else: ""})"

  @doc """
  A run of `decision` (a remux or transcode of `file`) starting at segment `start` of
  `boundaries` (`Thalia.Transcode.Segmenting`), writing into `dir`, with what `capabilities`
  says works here. `burn_text` is the text subtitle the decision burns in, nil for a picture
  one or none.
  """
  @spec new(
          MediaFile.t(),
          Decision.t(),
          burn_text() | nil,
          [non_neg_integer()],
          non_neg_integer(),
          String.t(),
          Capabilities.t()
        ) :: t()
  def new(
        %MediaFile{} = file,
        %Decision{method: method} = decision,
        burn_text,
        boundaries,
        start,
        dir,
        %Capabilities{} = capabilities
      )
      when method in [:remux, :transcode] do
    audio = audio(file, decision.audio, capabilities)
    video = video(file, decision, burn_text, audio, capabilities)
    copy = match?({:copy, _}, video)
    next = Enum.at(boundaries, start + 1)

    %__MODULE__{
      input: file.path,
      seek_ms: Segmenting.seek_ms(Enum.at(boundaries, start), next, copy),
      start_segment: start,
      video: video,
      copy_tag: copy_tag(file, video, decision.container),
      audio: audio,
      segments: decision.container,
      dir: dir,
      burst_seconds: burst_seconds(method),
      capabilities: capabilities
    }
  end

  @doc "Whether the run decodes on a GPU, so a failure might be fixed by `with_software_decode/1`."
  @spec decodes_on_gpu?(t()) :: boolean()
  def decodes_on_gpu?(%__MODULE__{video: %{decode_on: device}}), do: device != nil
  def decodes_on_gpu?(%__MODULE__{}), do: false

  @doc "The same run decoding in software: the fallback when the GPU refuses the stream."
  @spec with_software_decode(t()) :: t()
  def with_software_decode(%__MODULE__{video: %{decode_on: _} = video} = plan),
    do: %{plan | video: %{video | decode_on: nil}}

  def with_software_decode(%__MODULE__{} = plan), do: plan

  ## Video

  # Copied HEVC in fMP4 is tagged hvc1, as encoded HEVC is: the MP4 muxer writes hev1 for it,
  # which Apple's players refuse in HLS.
  defp copy_tag(file, {:copy, index}, :fmp4) do
    case Enum.find(file.streams, &(&1.stream_index == index)) do
      %{codec: "hevc"} -> "hvc1"
      _other -> nil
    end
  end

  defp copy_tag(_file, _video, _segments), do: nil

  defp video(_file, %Decision{video: nil}, _burn_text, _audio, _capabilities), do: nil

  defp video(_file, %Decision{video: %Track{copy: true} = t}, _burn_text, _audio, _capabilities),
    do: {:copy, t.stream_index}

  defp video(file, %Decision{video: %Track{} = track} = decision, burn_text, audio, capabilities) do
    source = stream!(file, track.stream_index)
    limits = track.target
    source_depth = source_depth(source)

    max_depth =
      if track.codec == "h264", do: 8, else: min(10, limits["maxBitDepth"] || 10)

    tone_map = tone_map?(source, limits, max_depth)
    depth = if tone_map, do: 8, else: min(if(source_depth > 8, do: 10, else: 8), max_depth)
    scale = fit(source.width, source.height, limits["maxWidth"], limits["maxHeight"])
    bitrate = video_bitrate(source, limits, decision.max_bitrate, audio, file)
    max_level = max_level(track.codec, limits)
    level = level(track.codec, source, scale, bitrate)

    # Too big for the level the device decodes: scale down until it fits.
    {scale, level} =
      if level && max_level && level > max_level do
        scale = fit_level(track.codec, source, scale, bitrate, max_level)
        {scale, level(track.codec, source, scale, bitrate)}
      else
        {scale, level}
      end

    {_, width, height} = scale || {:scale, source.width, source.height}

    steps =
      if(source.field_order not in [nil, :progressive], do: [:deinterlace], else: []) ++
        [scale, tone_map && :tone_map, burn_step(file, decision, burn_text, width, height)]

    encoder = Map.fetch!(capabilities.encoders, track.codec)

    %{
      stream: track.stream_index,
      codec: track.codec,
      encoder: encoder,
      source_codec: source.codec,
      source_depth: source_depth,
      decode_on: decode_on(capabilities, encoder, source, source_depth),
      steps: Enum.filter(steps, & &1),
      bit_depth: depth,
      bitrate: bitrate,
      level: level
    }
  end

  # The GPU the encoder runs on, when it decodes this stream; else nil, to decode in software.
  # The decoder probe only tries 4:2:0, which is mostly all GPUs decode.
  defp decode_on(capabilities, encoder, source, source_depth) do
    device = HwDevice.for_encoder(encoder.kind)
    profile = String.downcase(source.profile || "")

    if device != nil and
         Capabilities.can_decode?(capabilities, device, source.codec, source_depth) and
         not String.contains?(profile, ["4:2:2", "4:4:4", "rext"]),
       do: device
  end

  # Picture subtitles are overlaid at the frame's size, width x height.
  defp burn_step(_file, %Decision{subtitle: %{delivery: :burn}}, %{} = burn_text, _w, _h),
    do: {:burn_text, burn_text}

  defp burn_step(file, %Decision{subtitle: %{delivery: :burn, stream_index: index}}, nil, w, h) do
    subtitle = stream!(file, index)
    canvas = if subtitle.width && subtitle.height, do: {subtitle.width, subtitle.height}

    {:overlay, %{stream: index, canvas: canvas, width: w, height: h}}
  end

  defp burn_step(_file, _decision, _burn_text, _width, _height), do: nil

  # The stream's bit depth; unknown is read from its profile (Main 10, High 10, Main 12), and
  # only then taken as 8.
  defp source_depth(%MediaStream{bit_depth: depth}) when is_integer(depth), do: depth

  defp source_depth(%MediaStream{profile: profile}) do
    cond do
      profile && profile =~ ~r/\b12\b/ -> 12
      profile && profile =~ ~r/\b10\b/ -> 10
      true -> 8
    end
  end

  # HDR the device can't show, or can't get at this bit depth.
  defp tone_map?(%MediaStream{dynamic_range: range}, _limits, _max_depth)
       when range in [nil, :sdr],
       do: false

  defp tone_map?(_source, _limits, max_depth) when max_depth < 10, do: true

  defp tone_map?(source, limits, _max_depth),
    do:
      limits["dynamicRange"] != nil and
        not Decider.shows?(limits["dynamicRange"], source.dynamic_range)

  # The largest even size within the limits at the source's aspect ratio; nil when it fits.
  defp fit(width, height, _max_width, _max_height)
       when not is_integer(width) or not is_integer(height),
       do: nil

  defp fit(width, height, max_width, max_height) do
    s =
      Enum.min(
        [1.0, max_width && max_width / width, max_height && max_height / height]
        |> Enum.filter(& &1)
      )

    # Rounding down keeps it within the limits; even because 4:2:0 halves both.
    if s >= 1,
      do: nil,
      else: {:scale, max(2, div(trunc(width * s), 2) * 2), max(2, div(trunc(height * s), 2) * 2)}
  end

  # The device's limit in tenths: its raw HEVC level is three times that.
  defp max_level("hevc", %{"maxLevel" => level}), do: div(level, 3)
  defp max_level(_codec, %{"maxLevel" => level}), do: level
  defp max_level(_codec, _limits), do: nil

  # The largest of the usual sizes below the current one that the level allows; the smallest if none does.
  defp fit_level(codec, source, current, bitrate, max_level) do
    height = if current, do: elem(current, 2), else: source.height

    @heights
    |> Enum.filter(&(&1 < height))
    |> Enum.map(&fit(source.width, source.height, nil, &1))
    |> Enum.filter(& &1)
    |> Enum.reduce_while(current, fn scale, _smallest ->
      level = level(codec, source, scale, bitrate)
      if level && level <= max_level, do: {:halt, scale}, else: {:cont, scale}
    end)
  end

  # What the output needs, for H.264 and HEVC; nil for other codecs, or a source of unknown size.
  defp level(codec, source, scale, bitrate) do
    {width, height} =
      case scale do
        {:scale, w, h} -> {w, h}
        nil -> {source.width, source.height}
      end

    fps = if source.frame_rate && source.frame_rate > 0, do: source.frame_rate, else: 30

    cond do
      width == nil or height == nil -> nil
      codec == "h264" -> CodecLevels.h264(width, height, fps, bitrate)
      codec == "hevc" -> CodecLevels.hevc(width, height, fps, bitrate)
      true -> nil
    end
  end

  # The tighter of the device's cap for the codec and what the request's total leaves after
  # the audio; never more than the source had. Nil (a fixed quality) when nothing caps it.
  defp video_bitrate(source, limits, max_bitrate, audio, file) do
    left = max_bitrate && max_bitrate - audio_bitrate(audio, file)

    case Enum.filter([limits["maxBitrate"], left], & &1) do
      [] -> nil
      caps -> Enum.filter([source.bit_rate | caps], & &1) |> Enum.min() |> max(@min_video_bitrate)
    end
  end

  defp audio_bitrate(nil, _file), do: 0

  defp audio_bitrate({:copy, index}, file),
    do: stream!(file, index).bit_rate || @unknown_audio_bitrate

  # Lossless: about what FLAC stereo takes.
  defp audio_bitrate(%{bitrate: 0}, _file), do: 1_000_000
  defp audio_bitrate(%{bitrate: bitrate}, _file), do: bitrate

  ## Audio

  defp audio(_file, nil, _capabilities), do: nil
  defp audio(_file, %Track{copy: true} = track, _capabilities), do: {:copy, track.stream_index}

  defp audio(file, %Track{} = track, capabilities) do
    source = stream!(file, track.stream_index)

    channels =
      [source.channels || 2, track.target["maxChannels"], Map.get(@max_channels, track.codec, 8)]
      |> Enum.filter(& &1)
      |> Enum.min()

    %{
      stream: track.stream_index,
      codec: track.codec,
      encoder: Map.fetch!(capabilities.encoders, track.codec),
      channels: channels,
      bitrate: codec_bitrate(track.codec, channels)
    }
  end

  # Roughly transparent for each codec at this many channels; 0 for lossless, which takes none.
  defp codec_bitrate("flac", _channels), do: 0
  defp codec_bitrate("opus", channels), do: (48_000 * channels) |> max(96_000) |> min(512_000)
  defp codec_bitrate(_codec, channels), do: (64_000 * channels) |> max(128_000) |> min(640_000)

  defp stream!(%MediaFile{streams: streams} = file, index) do
    Enum.find(streams, &(&1.stream_index == index)) ||
      raise ArgumentError, "file #{file.id} has no stream #{index}"
  end

  ## The command

  @doc """
  The ffmpeg arguments (without the program). Following ffmpeg's own structure: global
  options, the input's options, `-i`, the filter graph, the output's options. `-progress` goes
  to stdout, for the session.
  """
  @spec args(t()) :: [String.t()]
  def args(%__MODULE__{} = plan) do
    seek = if plan.seek_ms > 0, do: ["-ss", secs(plan.seek_ms)], else: []

    {devices, decode, video} = video_args(plan.video, plan)

    global = ~w(-hide_banner -nostdin -nostats -loglevel warning -progress pipe:1 -y) ++ devices

    pacing = [
      "-readrate_initial_burst",
      Integer.to_string(plan.burst_seconds),
      "-readrate",
      "1",
      "-readrate_catchup",
      "4"
    ]

    offset = if plan.seek_ms > 0, do: ["-output_ts_offset", secs(plan.seek_ms)], else: []

    global ++
      seek ++
      pacing ++
      decode ++
      ["-i", plan.input] ++
      video ++
      audio_args(plan.audio) ++
      ~w(-sn -dn -map_metadata -1 -map_chapters -1) ++
      offset ++ ["-avoid_negative_ts", "disabled"] ++ hls_args(plan)
  end

  @doc """
  The ffmpeg arguments for the same run written to one MP4 at `output` instead of HLS
  segments, at full speed from the start, chapters kept (a download). `extra` goes before the
  output's format: more streams' `-map`s and the output's metadata.
  """
  @spec file_args(t(), [String.t()], String.t()) :: [String.t()]
  def file_args(%__MODULE__{} = plan, extra, output) do
    {devices, decode, video} = video_args(plan.video, plan)
    global = ~w(-hide_banner -nostdin -nostats -loglevel warning -progress pipe:1 -y) ++ devices

    global ++
      decode ++
      ["-i", plan.input] ++
      video ++
      audio_args(plan.audio) ++
      ~w(-dn -map_metadata:g -1 -map_chapters 0) ++
      extra ++ ~w(-movflags +faststart -f mp4) ++ [output]
  end

  # {global device options, the input's decode options, the output's video options}
  defp video_args(nil, _plan), do: {[], [], []}

  defp video_args({:copy, index}, plan) do
    tag = if plan.copy_tag, do: ["-tag:v", plan.copy_tag], else: []
    {[], [], ["-map", "0:#{index}", "-c:v", "copy"] ++ tag}
  end

  defp video_args(%{} = video, plan) do
    caps = plan.capabilities
    graph = graph(video, plan.seek_ms, caps)
    upload_to = HwDevice.upload_target(video.encoder.kind)

    gpu =
      cond do
        video.decode_on -> HwDevice.init_args(video.decode_on, caps.windows, caps.vaapi_device)
        upload_to -> HwDevice.init_args(upload_to, caps.windows, caps.vaapi_device)
        true -> []
      end

    # libplacebo's Vulkan device is the filter device then; uploads derive theirs from it.
    devices =
      cond do
        graph.vulkan ->
          vk = Capabilities.vulkan_device()
          gpu ++ ["-init_hw_device", vulkan_init(vk, video, caps), "-filter_hw_device", vk]

        graph.uploads ->
          gpu ++ ~w(-filter_hw_device gpu)

        true ->
          gpu
      end

    decode =
      if video.decode_on,
        do: HwDevice.decode_args(video.decode_on, video.source_codec, video.stream),
        else: []

    # The canvas a picture subtitle's pictures are placed on: without it ffmpeg guesses the
    # video's size, and rebuilds the filter graph when the first picture says otherwise.
    canvas =
      Enum.find_value(video.steps, [], fn
        {:overlay, %{stream: index, canvas: {w, h}}} -> ["-canvas_size:#{index}", "#{w}x#{h}"]
        _step -> nil
      end)

    tone_mapped =
      if :tone_map in video.steps,
        do: ~w(-color_primaries bt709 -color_trc bt709 -colorspace bt709),
        else: []

    output =
      ["-filter_complex", "#{graph.done}#{join(graph.chain)}[v]", "-map", "[v]"] ++
        ["-c:v", video.encoder.name] ++
        encoder_args(video, plan.segments) ++
        tone_mapped ++ ["-force_key_frames", Segmenting.force_key_frames()]

    {devices, decode ++ canvas, output}
  end

  # The Vulkan device, derived from the VAAPI one a VAAPI pipeline has, or from the VAAPI device
  # under Quick Sync on Linux, so frames can move between them.
  defp vulkan_init(vk, video, caps) do
    cond do
      video.decode_on == :vaapi or video.encoder.kind == :vaapi -> "vulkan=#{vk}@gpu"
      video.encoder.kind == :qsv and not caps.windows -> "vulkan=#{vk}@va"
      true -> "vulkan=" <> vk
    end
  end

  ## The filter graph

  # `[0:n]...[v]`, split at a burned-in picture subtitle:
  # `[0:n]...[main];[0:s]...[sub];[main][sub]overlay,...[v]`.
  # Built knowing where the frames are (`device`, nil for system memory): on a GPU each step
  # uses that GPU's filter when the build has it, and otherwise the frames are downloaded once
  # and stay in system memory. It ends in what the encoder takes.
  defp graph(video, seek_ms, caps) do
    graph = %{
      done: "[0:#{video.stream}]",
      # where the run starts in the file: its frames' timestamps start at 0
      seek_ms: seek_ms,
      chain: [],
      device: video.decode_on,
      depth: video.source_depth,
      # the system-memory pixel format, when a filter has just set it
      format: nil,
      # frames are uploaded to the encoder's device at the end
      uploads: false,
      # what the encoder takes from system memory, for libplacebo to give it straight away
      target_format: system_format(video),
      # libplacebo runs, so the filter device is Vulkan
      vulkan: false
    }

    video.steps
    |> Enum.reduce(graph, &step(&2, &1, caps))
    |> encoder_format(video, caps)
  end

  defp step(graph, :deinterlace, caps) do
    gpu =
      case graph.device do
        :cuda -> available(caps, "bwdif_cuda", "bwdif_cuda=mode=send_frame")
        :qsv -> available(caps, "deinterlace_qsv", "deinterlace_qsv")
        :vaapi -> available(caps, "deinterlace_vaapi", "deinterlace_vaapi")
        nil -> nil
      end

    gpu_or_cpu(graph, gpu, "bwdif=mode=send_frame")
  end

  defp step(graph, {:scale, w, h}, caps) do
    gpu =
      case graph.device do
        :cuda -> available(caps, "scale_cuda", "scale_cuda=w=#{w}:h=#{h}")
        :qsv -> available(caps, "scale_qsv", "scale_qsv=w=#{w}:h=#{h}")
        :vaapi -> available(caps, "scale_vaapi", "scale_vaapi=w=#{w}:h=#{h}")
        nil -> nil
      end

    gpu_or_cpu(graph, gpu, "scale=#{w}:#{h}")
  end

  # Quick Sync's on its own frames, else libplacebo, else zscale on the CPU. Always 8-bit SDR.
  defp step(%{device: :qsv} = graph, :tone_map, caps) do
    if Capabilities.tone_map?(caps, :qsv),
      do: %{graph | chain: graph.chain ++ [Capabilities.tone_map_filter(:qsv, "nv12")], depth: 8},
      else: tone_map_off_gpu(graph, caps)
  end

  defp step(graph, :tone_map, caps), do: tone_map_off_gpu(graph, caps)

  # Picture subtitles go on after whatever came before: on the frames' GPU when its overlay can
  # take them (the subtitle's pictures uploaded, the frames staying put), else in system memory.
  # ffmpeg sends the subtitle's picture with every video frame, and the overlay holds them until
  # their frame comes, so the upload pool must outnumber the frames in flight: Quick Sync's is
  # fixed, at Jellyfin's size; VAAPI's, given no size, grows.
  defp step(graph, {:overlay, %{canvas: canvas} = overlay}, caps) do
    size = "w=#{overlay.width}:h=#{overlay.height}"

    gpu =
      case canvas && graph.device do
        :qsv ->
          available(
            caps,
            "overlay_qsv",
            {"hwupload=extra_hw_frames=64,format=qsv", "overlay_qsv=#{size}:eof_action=pass"}
          )

        :vaapi ->
          available(caps, "overlay_vaapi", {"hwupload", "overlay_vaapi=#{size}:eof_action=pass"})

        _cpu ->
          nil
      end

    case gpu do
      {upload, filter} ->
        %{
          graph
          | done:
              "#{graph.done}#{join(graph.chain)}[main];[0:#{overlay.stream}]format=bgra," <>
                "#{upload}[sub];[main][sub]",
            chain: [filter],
            uploads: true
        }

      nil ->
        graph = download(graph)

        %{
          graph
          | done:
              "#{graph.done}#{join(graph.chain)}[main];" <>
                "[0:#{overlay.stream}]scale=#{overlay.width}:#{overlay.height}[sub];[main][sub]",
            chain: ["overlay=eof_action=pass"],
            format: nil
        }
    end
  end

  # libass, in system memory. A seeked run's frames start at 0, so they're shifted to file time
  # around it, where the subtitle's events are.
  defp step(graph, {:burn_text, %{ass: ass, fonts: fonts}}, _caps) do
    shift = if graph.seek_ms > 0, do: "#{secs(graph.seek_ms)}/TB"
    fonts = if fonts, do: ":fontsdir=" <> filter_value(fonts), else: ""

    graph
    |> download()
    |> then(&if(shift, do: cpu(&1, "setpts=PTS+" <> shift), else: &1))
    |> cpu("subtitles=f=" <> filter_value(ass) <> fonts)
    |> then(&if(shift, do: cpu(&1, "setpts=PTS-" <> shift), else: &1))
  end

  # A path as a filter option's value inside a filter graph: escaped for the option, then for
  # the graph. Forward slashes, which ffmpeg takes on Windows too.
  defp tone_map_off_gpu(graph, caps) do
    if Capabilities.tone_map?(caps, :libplacebo) do
      # Straight to the encoder's format: libplacebo converts on the GPU as it goes.
      graph = download(graph)
      filter = Capabilities.tone_map_filter(:libplacebo, graph.target_format)

      %{
        graph
        | chain: graph.chain ++ [filter],
          format: graph.target_format,
          depth: 8,
          vulkan: true
      }
    else
      %{cpu(graph, @tone_map) | depth: 8}
    end
  end

  defp filter_value(path) do
    path
    |> String.replace("\\", "/")
    |> escape(~c"\\':")
    |> escape(~c"\\'[],;")
  end

  defp escape(value, special),
    do: for(<<c <- value>>, into: "", do: if(c in special, do: <<?\\, c>>, else: <<c>>))

  # The encoder's pixel format at the end: converted on the GPU when possible, uploaded for
  # the encoders that take frames from their own device (Quick Sync, VAAPI).
  defp encoder_format(graph, video, caps) do
    graph =
      if graph.device && graph.depth != video.bit_depth do
        {nv, qsv} = if video.bit_depth == 10, do: {"p010le", "p010"}, else: {"nv12", "nv12"}

        gpu =
          case graph.device do
            :cuda -> available(caps, "scale_cuda", "scale_cuda=format=" <> nv)
            :qsv -> available(caps, "vpp_qsv", "vpp_qsv=format=" <> qsv)
            :vaapi -> available(caps, "scale_vaapi", "scale_vaapi=format=" <> qsv)
          end

        if gpu,
          do: %{graph | chain: graph.chain ++ [gpu], depth: video.bit_depth},
          else: download(graph)
      else
        graph
      end

    if graph.device do
      graph
    else
      format = system_format(video)

      chain =
        if format == graph.format, do: graph.chain, else: graph.chain ++ ["format=" <> format]

      case HwDevice.upload_target(video.encoder.kind) do
        # With libplacebo the filter device is Vulkan: FFmpeg resolves the derived device to
        # the one the Vulkan device was derived from.
        :vaapi ->
          upload = if graph.vulkan, do: "hwupload=derive_device=vaapi", else: "hwupload"
          %{graph | chain: chain ++ [upload], uploads: true}

        :qsv ->
          upload =
            if graph.vulkan,
              do: "hwupload=derive_device=qsv:extra_hw_frames=64",
              else: "hwupload=extra_hw_frames=64"

          %{graph | chain: chain ++ [upload, "format=qsv"], uploads: true}

        nil ->
          %{graph | chain: chain}
      end
    end
  end

  # What the encoder takes from system memory: NV12/P010 for GPU encoders, planar YUV for software.
  defp system_format(%{encoder: %{kind: :software}, bit_depth: 10}), do: "yuv420p10le"
  defp system_format(%{encoder: %{kind: :software}}), do: "yuv420p"
  defp system_format(%{bit_depth: 10}), do: "p010le"
  defp system_format(_video), do: "nv12"

  defp gpu_or_cpu(%{device: device} = graph, gpu, _cpu) when device != nil and gpu != nil,
    do: %{graph | chain: graph.chain ++ [gpu]}

  defp gpu_or_cpu(graph, _gpu, cpu), do: cpu(graph, cpu)

  defp cpu(graph, filter) do
    graph = download(graph)
    %{graph | chain: graph.chain ++ [filter], format: nil}
  end

  defp download(%{device: nil} = graph), do: graph

  defp download(graph) do
    format = HwDevice.download_format(graph.depth)

    %{
      graph
      | chain: graph.chain ++ ["hwdownload", "format=" <> format],
        format: format,
        device: nil
    }
  end

  # The filter when the build has it, else nil.
  defp available(caps, name, filter), do: if(Capabilities.filter?(caps, name), do: filter)

  defp join([]), do: "null"
  defp join(chain), do: Enum.join(chain, ",")

  ## Encoder settings

  # A speed-leaning preset, then either a fixed quality or that quality capped at the bitrate.
  # Forced keyframes must be IDR frames: the HLS muxer can only cut at those. Profile and level
  # are set, not left to the encoder: the master playlist declares them.
  defp encoder_args(%{encoder: encoder} = video, segments) do
    max = video.bitrate && Integer.to_string(video.bitrate)
    buf = video.bitrate && Integer.to_string(video.bitrate * 2)
    capped = ["-b:v", max, "-maxrate", max, "-bufsize", buf]

    rate =
      case encoder.kind do
        :software ->
          software(video, max) ++
            if(max && encoder.name != "libvpx-vp9",
              do: ["-maxrate", max, "-bufsize", buf],
              else: []
            )

        :nvenc ->
          ~w(-preset p4 -forced-idr 1 -rc vbr -cq 23) ++ if(max, do: capped, else: ~w(-b:v 0))

        :qsv ->
          ~w(-preset veryfast -forced_idr 1) ++ if(max, do: capped, else: ~w(-global_quality 23))

        :amf ->
          ~w(-quality speed -forced_idr 1) ++
            if(max, do: ["-rc", "vbr_peak" | capped], else: ~w(-rc qvbr -qvbr_quality_level 23))

        :vaapi ->
          if max, do: ["-rc_mode", "VBR" | capped], else: ~w(-rc_mode CQP -qp 23)
      end

    rate ++ profile(video, segments) ++ level_args(video)
  end

  defp software(%{encoder: %{name: "libx264"}}, _max),
    do: ~w(-preset veryfast -forced-idr 1 -crf 23)

  # x265 takes the level among its own params.
  defp software(%{encoder: %{name: "libx265"}, level: level}, _max) do
    params = "log-level=error" <> if(level, do: ":level-idc=#{CodecLevels.name(level)}", else: "")
    ~w(-preset veryfast -forced-idr 1 -crf 26 -x265-params) ++ [params]
  end

  defp software(%{encoder: %{name: "libsvtav1"}}, _max), do: ~w(-preset 10 -crf 32)

  # Constrained quality: -b:v is the cap, 0 for none.
  defp software(%{encoder: %{name: "libvpx-vp9"}}, max),
    do: ~w(-deadline realtime -cpu-used 8 -row-mt 1 -crf 33 -b:v) ++ [max || "0"]

  defp profile(%{codec: "h264"}, _segments), do: ~w(-profile:v high)

  defp profile(%{codec: "hevc", bit_depth: depth}, segments),
    do:
      ["-profile:v", if(depth == 10, do: "main10", else: "main")] ++
        if(segments == :fmp4, do: ~w(-tag:v hvc1), else: [])

  defp profile(_video, _segments), do: []

  # Encoders mostly take the level by name (4.1); Quick Sync takes it in tenths for both H.264
  # and HEVC (41); x265 among its own params (software/2); AMF picks one itself.
  defp level_args(%{level: nil}), do: []

  defp level_args(%{encoder: %{kind: :qsv}, level: level}),
    do: ["-level", Integer.to_string(level)]

  defp level_args(%{encoder: %{kind: kind}, level: level}) when kind in [:nvenc, :vaapi],
    do: ["-level", CodecLevels.name(level)]

  defp level_args(%{encoder: %{name: "libx264"}, level: level}),
    do: ["-level", CodecLevels.name(level)]

  defp level_args(_video), do: []

  defp audio_args(nil), do: []
  defp audio_args({:copy, index}), do: ["-map", "0:#{index}", "-c:a", "copy"]

  defp audio_args(%{} = audio) do
    bitrate = if audio.bitrate > 0, do: ["-b:a", Integer.to_string(audio.bitrate)], else: []

    [
      "-map",
      "0:#{audio.stream}",
      "-c:a",
      audio.encoder.name,
      "-ac",
      Integer.to_string(audio.channels)
    ] ++
      bitrate
  end

  defp hls_args(plan) do
    # Forward slashes even on Windows: the HLS muxer finds the playlist's directory (where it
    # writes init.mp4) by its last '/', and with backslashes writes it to the working directory.
    dir = String.replace(plan.dir, "\\", "/")
    fmp4 = plan.segments == :fmp4

    [
      "-f",
      "hls",
      "-hls_time",
      Segmenting.hls_time(match?({:copy, _}, plan.video)),
      "-hls_list_size",
      "0",
      "-hls_segment_type",
      if(fmp4, do: "fmp4", else: "mpegts"),
      "-start_number",
      Integer.to_string(plan.start_segment),
      # Segments appear under their own name only once complete.
      "-hls_flags",
      "temp_file"
    ] ++
      if(fmp4,
        do: [
          "-hls_fmp4_init_filename",
          Segmenting.init_segment(),
          # Fragments carry their file-time start in tfdt. Without this a seeked run starts
          # its tfdt at 0 and puts the offset in an edit list in its own init.mp4, which a
          # player holding the first run's init never sees: the segment lands at the wrong time.
          "-hls_segment_options",
          "movflags=+frag_discont"
        ],
        else: []
      ) ++
      [
        "-hls_segment_filename",
        "#{dir}/%d#{Segmenting.extension(plan.segments)}",
        # ffmpeg's own playlist; the session serves one built from the boundaries instead.
        "#{dir}/#{Segmenting.ffmpeg_playlist()}"
      ]
  end

  defp secs(ms), do: :erlang.float_to_binary(ms / 1000, decimals: 3)
end

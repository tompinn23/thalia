defmodule Thalia.Transcode.Capabilities do
  @moduledoc """
  What the ffmpeg build (`Thalia.FFmpeg`) can do on this machine, found once at startup:

    * `encoders` - for each codec, the encoder that works, best first: a GPU encoder if one
      does, else software. `ffmpeg -encoders` only lists what's compiled in (the build has NVENC,
      Quick Sync and AMF everywhere), so each candidate gets a one-frame trial encode, which
      fails fast when its hardware or driver is missing.
    * `decoders` - for each GPU that encodes, the formats it decodes, which depends on its
      generation and can't be read from ffmpeg. A tiny sample of each format is encoded in
      software, then decoded on the GPU with `hwdownload`, which fails unless the frames really
      are on the GPU, so ffmpeg's silent fallback to software decoding shows as a failure.
    * `filters` - the filters compiled in (`scale_cuda`, ...).
    * `tone_mappers` - the GPU tone mappers that work (`tone_map_filter/2`): `:libplacebo` on
      any Vulkan GPU, `:qsv` (`vpp_qsv`) on Quick Sync frames. Each is trial-run on one frame
      of HDR10, since the build having the filter says nothing about the machine having a
      Vulkan driver (headless servers and containers often lack one) or an Intel GPU. Without
      one, tone mapping is zscale on the CPU.

  `config :thalia, :transcode`: `hardware` (default true; false for software only),
  `hardware_order` (GPU encoder kinds to try, best first; one left out isn't used, default
  `[:nvenc, :qsv, :amf, :vaapi]`), `vaapi_device` (the DRM render node, default
  `/dev/dri/renderD128`).

  The probe runs in this process's `handle_continue`, so a caller asking meanwhile waits for it.
  """
  use GenServer

  require Logger

  alias Thalia.FFmpeg
  alias Thalia.Transcode.HwDevice

  @type encoder :: %{name: String.t(), codec: String.t(), kind: HwDevice.kind()}
  @type format :: {String.t(), pos_integer()}

  @type t :: %__MODULE__{
          encoders: %{String.t() => encoder()},
          filters: MapSet.t(String.t()),
          decoders: %{HwDevice.t() => MapSet.t(format())},
          tone_mappers: MapSet.t(tone_mapper()),
          windows: boolean(),
          vaapi_device: String.t()
        }

  @type tone_mapper :: :libplacebo | :qsv

  defstruct encoders: %{},
            filters: MapSet.new(),
            decoders: %{},
            tone_mappers: MapSet.new(),
            windows: false,
            vaapi_device: ""

  # One gray frame tagged as HDR10, which is all the tone mappers look at.
  @hdr10_source "color=gray:s=256x256:r=25,format=~s," <>
                  "setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc:range=tv"

  # Per codec, best first: hardware, then software. libvpx-vp9 is too slow to transcode live.
  @video [
    {"h264_nvenc", "h264", :nvenc},
    {"h264_qsv", "h264", :qsv},
    {"h264_amf", "h264", :amf},
    {"h264_vaapi", "h264", :vaapi},
    {"libx264", "h264", :software},
    {"hevc_nvenc", "hevc", :nvenc},
    {"hevc_qsv", "hevc", :qsv},
    {"hevc_amf", "hevc", :amf},
    {"hevc_vaapi", "hevc", :vaapi},
    {"libx265", "hevc", :software},
    {"av1_nvenc", "av1", :nvenc},
    {"av1_qsv", "av1", :qsv},
    {"av1_amf", "av1", :amf},
    {"av1_vaapi", "av1", :vaapi},
    {"libsvtav1", "av1", :software},
    {"vp9_qsv", "vp9", :qsv},
    {"vp9_vaapi", "vp9", :vaapi}
  ]

  @audio [
    {"aac", "aac", :software},
    {"libopus", "opus", :software},
    {"libmp3lame", "mp3", :software},
    {"ac3", "ac3", :software},
    {"eac3", "eac3", :software},
    {"flac", "flac", :software}
  ]

  # Formats GPU decoders are tried on: {format, software encoder, pixel format, its options}.
  @samples [
    {{"h264", 8}, "libx264", "yuv420p", []},
    {{"hevc", 8}, "libx265", "yuv420p", ["-x265-params", "log-level=error"]},
    {{"hevc", 10}, "libx265", "yuv420p10le", ["-x265-params", "log-level=error"]},
    {{"av1", 8}, "libsvtav1", "yuv420p", []},
    {{"av1", 10}, "libsvtav1", "yuv420p10le", []},
    {{"vp9", 8}, "libvpx-vp9", "yuv420p", ["-deadline", "realtime"]},
    {{"vp9", 10}, "libvpx-vp9", "yuv420p10le", ["-deadline", "realtime"]},
    {{"mpeg2video", 8}, "mpeg2video", "yuv420p", []}
  ]

  @trial_timeout :timer.seconds(15)

  def start_link(_opts), do: GenServer.start_link(__MODULE__, :ok, name: __MODULE__)

  @doc "What this machine can do; waits for the startup probe when it's still running."
  @spec get() :: t()
  def get, do: GenServer.call(__MODULE__, :get, :timer.minutes(5))

  @doc "What this machine can do, or nil while the startup probe is still running; never waits."
  @spec probed() :: t() | nil
  def probed, do: :persistent_term.get({__MODULE__, :probed}, nil)

  @doc "Whether the GPU decodes this format; anything not probed counts as no."
  @spec can_decode?(t(), HwDevice.t(), String.t(), pos_integer()) :: boolean()
  def can_decode?(%__MODULE__{decoders: decoders}, device, codec, bit_depth),
    do: decoders |> Map.get(device, MapSet.new()) |> MapSet.member?({codec, bit_depth})

  @doc "Whether this GPU tone mapper works here."
  @spec tone_map?(t(), tone_mapper()) :: boolean()
  def tone_map?(%__MODULE__{tone_mappers: mappers}, mapper), do: MapSet.member?(mappers, mapper)

  @doc """
  The tone mapper's filter, HDR (PQ, HLG) to SDR BT.709. libplacebo (BT.2390, the ITU's
  reference curve, applying Dolby Vision RPUs when present) takes frames in system memory and
  returns them there in `format`, converting on the GPU as it goes; `vpp_qsv` works on Quick
  Sync frames and always gives 8-bit NV12.
  """
  @spec tone_map_filter(tone_mapper(), String.t()) :: String.t()
  def tone_map_filter(:libplacebo, format),
    do:
      "libplacebo=tonemapping=bt.2390:colorspace=bt709:color_primaries=bt709:color_trc=bt709" <>
        ":range=tv:format=" <> format

  def tone_map_filter(:qsv, _format),
    do:
      "vpp_qsv=tonemap=1:format=nv12:out_color_matrix=bt709:out_color_primaries=bt709" <>
        ":out_color_transfer=bt709"

  @doc "The Vulkan device libplacebo runs on is made under this name: `-filter_hw_device vk`."
  @spec vulkan_device() :: String.t()
  def vulkan_device, do: "vk"

  @doc "Whether the build has this filter."
  @spec filter?(t(), String.t()) :: boolean()
  def filter?(%__MODULE__{filters: filters}, name), do: MapSet.member?(filters, name)

  @impl true
  def init(:ok), do: {:ok, nil, {:continue, :probe}}

  @impl true
  def handle_continue(:probe, nil) do
    capabilities = probe()
    :persistent_term.put({__MODULE__, :probed}, capabilities)
    {:noreply, capabilities}
  end

  @impl true
  def handle_call(:get, _from, capabilities), do: {:reply, capabilities, capabilities}

  ## The probe

  defp probe do
    config = Application.get_env(:thalia, :transcode, [])
    hardware = Keyword.get(config, :hardware, true)

    order =
      if hardware,
        do: Keyword.get(config, :hardware_order, [:nvenc, :qsv, :amf, :vaapi]),
        else: []

    started = System.monotonic_time(:millisecond)

    base = %__MODULE__{
      windows: match?({:win32, _}, :os.type()),
      vaapi_device: Keyword.get(config, :vaapi_device, "/dev/dri/renderD128"),
      filters: listing(~w(-filters), ~r/^\s*[TSC.]{2,3}\s+(\S+)\s+\S*->\S*\s/)
    }

    compiled = listing(~w(-encoders), ~r/^\s[VAS][A-Z.]{5}\s+(\S+)/)
    Logger.info("Probing encoders: GPU encoders tried in this order: #{inspect(order)}")

    encoders =
      (@video ++ @audio)
      |> Enum.filter(fn {name, _codec, kind} ->
        MapSet.member?(compiled, name) and (kind == :software or kind in order)
      end)
      |> Enum.sort_by(fn {_name, _codec, kind} ->
        if kind == :software, do: length(order), else: Enum.find_index(order, &(&1 == kind))
      end)
      |> Enum.group_by(fn {_name, codec, _kind} -> codec end)
      # Codecs at once; within a codec in order, stopping at the first that works. That keeps
      # at most one trial per codec on the GPU at once (consumer NVENC caps sessions).
      |> Task.async_stream(
        fn {codec, candidates} -> {codec, Enum.find(candidates, &encodes?(&1, base))} end,
        timeout: :infinity,
        ordered: false
      )
      |> Enum.flat_map(fn
        {:ok, {_codec, nil}} -> []
        {:ok, {codec, {name, codec, kind}}} -> [{codec, %{name: name, codec: codec, kind: kind}}]
      end)
      |> Map.new()

    # Only GPUs that encode are worth decoding on: frames go straight from one to the other.
    devices =
      encoders
      |> Map.values()
      |> Enum.map(&HwDevice.for_encoder(&1.kind))
      |> Enum.reject(&is_nil/1)
      |> Enum.uniq()

    capabilities = %{
      base
      | encoders: encoders,
        decoders: probe_decoders(devices, base),
        tone_mappers: probe_tone_mappers(devices, base)
    }

    Logger.info(
      "Encoders: #{encoders |> Map.values() |> Enum.map_join(", ", &"#{&1.codec}=#{&1.name}")} " <>
        "(#{System.monotonic_time(:millisecond) - started} ms)"
    )

    capabilities
  end

  # The names a listing (-encoders, -filters) gives, by its line pattern.
  defp listing(args, line) do
    on_line = fn text, names ->
      case Regex.run(line, text, capture: :all_but_first) do
        [name] -> MapSet.put(names, name)
        nil -> names
      end
    end

    case FFmpeg.run(["-hide_banner", "-nostdin" | args], @trial_timeout, MapSet.new(), on_line) do
      {:ok, names} -> names
      {:error, message} -> raise "ffmpeg #{Enum.join(args, " ")} failed: #{message}"
    end
  end

  # One frame of black video, or a tenth of a second of silence, into the null muxer.
  defp encodes?({name, _codec, kind} = encoder, capabilities) do
    input =
      if encoder in @audio do
        ~w(-f lavfi -i anullsrc=r=48000:cl=stereo -t 0.1 -c:a) ++ [name]
      else
        # 256x256: above every hardware encoder's minimum size, and cheap.
        upload =
          if kind == :vaapi,
            do:
              HwDevice.init_args(:vaapi, false, capabilities.vaapi_device) ++
                ~w(-filter_hw_device gpu),
            else: []

        format = if kind == :vaapi, do: ~w(-vf format=nv12,hwupload), else: ~w(-pix_fmt yuv420p)

        upload ++
          ~w(-f lavfi -i color=black:s=256x256:r=25 -frames:v 1) ++ format ++ ["-c:v", name]
      end

    case trial(input ++ ~w(-f null -)) do
      :ok ->
        if kind != :software, do: Logger.info("#{name}: works")
        true

      {:error, message} ->
        # A GPU encoder failing is the usual reason transcoding is slow: say so, and why.
        Logger.info("#{name}: unavailable. ffmpeg said: #{message}")
        false
    end
  end

  # Each GPU tone mapper the build has, on one frame of HDR10; Quick Sync's only where it encodes.
  defp probe_tone_mappers(devices, capabilities) do
    mappers =
      for {mapper, filter} <- [libplacebo: "libplacebo", qsv: "vpp_qsv"],
          MapSet.member?(capabilities.filters, filter),
          mapper != :qsv or :qsv in devices,
          tone_maps?(mapper, capabilities),
          into: MapSet.new(),
          do: mapper

    Logger.info(
      "GPU tone mapping: " <>
        if(Enum.empty?(mappers),
          do: "none (zscale on the CPU)",
          else: inspect(MapSet.to_list(mappers))
        )
    )

    mappers
  end

  defp tone_maps?(mapper, capabilities) do
    {devices, input_format, filter} =
      case mapper do
        :libplacebo ->
          {[
             "-init_hw_device",
             "vulkan=" <> vulkan_device(),
             "-filter_hw_device",
             vulkan_device()
           ], "yuv420p10le", tone_map_filter(:libplacebo, "yuv420p")}

        :qsv ->
          {HwDevice.init_args(:qsv, capabilities.windows, capabilities.vaapi_device) ++
             ~w(-filter_hw_device gpu), "p010le",
           "hwupload=extra_hw_frames=16," <>
             tone_map_filter(:qsv, "nv12") <> ",hwdownload,format=nv12"}
      end

    source = :io_lib.format(@hdr10_source, [input_format]) |> IO.iodata_to_binary()

    case trial(
           devices ++
             ["-f", "lavfi", "-i", source, "-frames:v", "1", "-vf", filter, "-f", "null", "-"]
         ) do
      :ok ->
        true

      {:error, message} ->
        Logger.info("#{mapper} tone mapping unavailable. ffmpeg said: #{message}")
        false
    end
  end

  defp probe_decoders([], _capabilities), do: %{}

  defp probe_decoders(devices, capabilities) do
    dir =
      Path.join(System.tmp_dir!(), "thalia-decode-probe-#{System.unique_integer([:positive])}")

    File.mkdir_p!(dir)

    try do
      # One small file per format whose software encoder is there.
      samples =
        Enum.flat_map(@samples, fn {format, encoder, pixel_format, extra} ->
          file = sample_file(dir, format)

          args =
            ~w(-f lavfi -i color=black:s=256x256:r=25 -frames:v 2 -pix_fmt) ++
              [pixel_format, "-c:v", encoder]

          case trial(args ++ extra ++ [file]) do
            :ok -> [{format, file}]
            {:error, _no_encoder} -> []
          end
        end)

      devices
      |> Task.async_stream(fn device -> {device, decodable(device, samples, capabilities)} end,
        timeout: :infinity
      )
      |> Map.new(fn {:ok, result} -> result end)
    after
      File.rm_rf!(dir)
    end
  end

  defp sample_file(dir, {codec, depth}), do: Path.join(dir, "#{codec}-#{depth}.mkv")

  defp decodable(device, samples, capabilities) do
    formats =
      samples
      |> Enum.filter(fn {{codec, depth}, file} ->
        args =
          HwDevice.init_args(device, capabilities.windows, capabilities.vaapi_device) ++
            HwDevice.decode_args(device, codec, 0) ++
            ["-i", file, "-vf", "hwdownload,format=" <> HwDevice.download_format(depth)] ++
            ~w(-f null -)

        trial(args) == :ok
      end)
      |> MapSet.new(fn {format, _file} -> format end)

    Logger.info(
      "#{device} decodes: #{formats |> Enum.map(fn {c, d} -> "#{c}/#{d}" end) |> Enum.sort() |> Enum.join(", ")}"
    )

    formats
  end

  defp trial(args) do
    case FFmpeg.run(
           ~w(-hide_banner -nostdin -loglevel error) ++ args,
           @trial_timeout,
           nil,
           fn _line, acc -> acc end
         ) do
      {:ok, nil} -> :ok
      {:error, message} -> {:error, message |> String.split("\n", trim: true) |> Enum.join(" | ")}
    end
  end
end

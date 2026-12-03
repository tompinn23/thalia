defmodule Thalia.Server do
  @moduledoc """
  Server settings and status for the admin pages: settings, the server's
  addresses, who is playing what, and what ffmpeg and the hardware can do.
  See `Thalia.Server.Setting` and `Thalia.Server.Playing`.

  Settings are `Thalia.Server.Settings`'s.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Accounts.User
  alias Thalia.{Media, NowPlaying, OAuth, Repo}
  alias Thalia.Server.{Playing, Setting, Settings}
  alias Thalia.FFmpeg
  alias Thalia.Security
  alias Thalia.Transcode.Capabilities

  @typedoc """
  The API's `SystemInfo`. `id` is stable for the life of the server's data;
  `url` is the primary address sign-in goes through (nil when not set);
  `endpoints` is every address it can be reached at, `url` first.
  """
  @type system_info :: %{
          id: String.t(),
          name: String.t(),
          version: String.t(),
          url: String.t() | nil,
          endpoints: [String.t()]
        }

  @typedoc """
  The API's `HardwareReport`: what ffmpeg can do here.

      %{
        ffmpeg: "/usr/bin/ffmpeg", ffmpeg_version: "7.1",
        hardware_enabled: true, windows: false,
        render_device: "/dev/dri/renderD128", render_device_present: true,
        encoders: [%{codec: "h264", encoder: "h264_qsv", kind: :qsv, hardware: true}],
        decoders: [%{device: :qsv, formats: ["hevc/10"]}],
        tone_mappers: ["libplacebo"], cpu_tone_mapping: true, filters: ["scale_qsv"],
        load: %{transcodes: 0, remuxes: 1, direct_plays: 2, max_transcodes: nil, max_remuxes: nil},
        notes: []
      }

  `render_device_present` is nil on Windows, which has no render node. Thalia doesn't limit how
  many transcodes or remuxes run at once, so `max_transcodes` and `max_remuxes` are nil.
  """
  @type hardware_report :: %{
          ffmpeg: String.t(),
          ffmpeg_version: String.t(),
          hardware_enabled: boolean(),
          windows: boolean(),
          render_device: String.t() | nil,
          render_device_present: boolean() | nil,
          encoders: [%{codec: String.t(), encoder: String.t(), kind: atom(), hardware: boolean()}],
          decoders: [%{device: atom(), formats: [String.t()]}],
          tone_mappers: [String.t()],
          cpu_tone_mapping: boolean(),
          filters: [String.t()],
          load: %{
            transcodes: non_neg_integer(),
            remuxes: non_neg_integer(),
            direct_plays: non_neg_integer(),
            max_transcodes: nil,
            max_remuxes: nil
          },
          notes: [String.t()]
        }

  @doc "Settings in the given groups (`:server`, `:playback`, `:thumbnails`, `:security`)."
  @spec list_settings(Scope.t(), [Setting.group()]) :: [Setting.t()]
  def list_settings(%Scope{} = _scope, groups), do: Settings.list(groups)

  @doc "Saves a setting's value; nil goes back to the default."
  @spec save_setting(Scope.t(), String.t(), String.t() | nil) ::
          {:ok, Setting.t()} | {:error, :not_found | :locked | {:invalid, String.t()}}
  def save_setting(%Scope{} = scope, key, value) do
    with {:ok, setting} <- Settings.save(key, value) do
      detail = if value, do: "#{key} = #{value}", else: "#{key} back to its default"
      Security.record("setting_changed", user: scope.user, by: scope, detail: detail)
      {:ok, setting}
    end
  end

  @doc """
  Who this server is, for anyone: a client checks it before signing in. `url` is the OAuth
  issuer (`THALIA_ISSUER`), the only address tokens are valid for, so clients switch to it.
  """
  @spec system_info() :: system_info()
  def system_info do
    url = OAuth.issuer()

    %{
      id: server_id(),
      name: Keyword.get(Application.get_env(:thalia, :server, []), :name, "calliope"),
      version: to_string(Application.spec(:thalia, :vsn)),
      url: url,
      endpoints: [url]
    }
  end

  # Made the first time it's asked for and kept in the data folder, so it lasts as long as the
  # data. Written exclusively: of two first requests at once, both answer with the one kept.
  defp server_id do
    path = Path.join(Application.fetch_env!(:thalia, :data_dir), "server-id")

    case File.read(path) do
      {:ok, id} ->
        String.trim(id)

      {:error, :enoent} ->
        File.mkdir_p!(Path.dirname(path))

        case File.write(path, Ecto.UUID.generate(), [:exclusive]) do
          :ok -> server_id()
          {:error, :eexist} -> server_id()
        end
    end
  end

  @doc ~S"""
  This machine's IPv4 addresses with the server's port, as suggestions of where it can be
  reached: `%{url: "http://192.168.1.20:4000", interface_name: "eth0"}`, by URL. Interfaces
  that are down, loopback and link-local (169.254.x.x) addresses are left out, and when the
  server listens on one address (`LISTEN_ADDRESS`) only that one is. Whether a route works,
  and any TLS or proxy in front, is up to whoever runs it.
  """
  @spec detected_addresses(Scope.t()) :: [%{url: String.t(), interface_name: String.t()}]
  def detected_addresses(%Scope{} = _scope) do
    http = ThaliaWeb.Endpoint.config(:http)
    listen = http[:ip]
    every_interface? = listen in [nil, {0, 0, 0, 0}, {0, 0, 0, 0, 0, 0, 0, 0}]

    interfaces =
      case :inet.getifaddrs() do
        {:ok, interfaces} ->
          interfaces

        {:error, reason} ->
          raise "listing network interfaces failed: #{:inet.format_error(reason)}"
      end

    for {name, opts} <- interfaces,
        :up in opts[:flags] and :loopback not in opts[:flags],
        {:addr, {a, b, _, _} = ip} <- opts,
        {a, b} != {169, 254},
        every_interface? or ip == listen do
      %{url: "http://#{:inet.ntoa(ip)}:#{http[:port]}", interface_name: to_string(name)}
    end
    |> Enum.sort_by(&String.downcase(&1.url))
  end

  @doc """
  Every player playing something now (`Thalia.NowPlaying`), the longest playing first. A player
  whose item or account has gone since (a rescan removed it, an admin deleted it) is left out.
  """
  @spec now_playing(Scope.t()) :: [Playing.t()]
  def now_playing(%Scope{} = scope) do
    for entry <- NowPlaying.active(),
        %{item: item, show: show} <- [Media.get_watch_info(scope, entry.item_id)],
        %User{username: username} <- [Repo.get(User, entry.user_id)] do
      decision = entry.decision

      %Playing{
        id: entry.id,
        user_id: entry.user_id,
        username: username,
        item: item,
        show_title: show && show.title,
        file_id: decision.file_id,
        device: entry.device,
        method: decision.method,
        reasons: decision.reasons,
        session: entry.session,
        state: if(NowPlaying.paused?(entry), do: :paused, else: :playing),
        started_at: DateTime.from_unix!(entry.started_at, :millisecond),
        last_seen_at: DateTime.from_unix!(entry.last_seen_at, :millisecond),
        position_ms: entry.position_ms,
        video: decision.video && Map.take(decision.video, [:codec, :copy]),
        audio: decision.audio && Map.take(decision.audio, [:codec, :copy]),
        subtitle: decision.subtitle && decision.subtitle.delivery
      }
    end
  end

  # The filters worth listing: hardware frames and conversions, not the hundreds of others.
  @hardware_filters ~r/(_cuda|_qsv|_vaapi|_opencl|_vulkan|_npp)$|^(hwupload|hwdownload|hwmap|zscale|tonemap|libplacebo|vpp_qsv)$/

  @doc """
  What ffmpeg can do here (`Thalia.Transcode.Capabilities`), and what's playing now; nil while
  the startup probe is still running. Never waits for it.
  """
  @spec hardware_report(Scope.t()) :: hardware_report() | nil
  def hardware_report(%Scope{} = _scope) do
    with %Capabilities{} = caps <- Capabilities.probed() do
      hardware_enabled =
        Keyword.get(Application.get_env(:thalia, :transcode, []), :hardware, true)

      render_device_present = if !caps.windows, do: File.exists?(caps.vaapi_device)

      cpu_tone_mapping =
        Capabilities.filter?(caps, "zscale") and Capabilities.filter?(caps, "tonemap")

      encoders =
        caps.encoders
        |> Map.values()
        |> Enum.sort_by(&{&1.kind == :software, &1.codec})
        |> Enum.map(
          &%{codec: &1.codec, encoder: &1.name, kind: &1.kind, hardware: &1.kind != :software}
        )

      %{
        ffmpeg: FFmpeg.executable(),
        ffmpeg_version: FFmpeg.version(),
        hardware_enabled: hardware_enabled,
        windows: caps.windows,
        render_device: caps.vaapi_device,
        render_device_present: render_device_present,
        encoders: encoders,
        decoders:
          for {device, formats} <- Enum.sort(caps.decoders) do
            %{
              device: device,
              formats: formats |> Enum.sort() |> Enum.map(fn {c, d} -> "#{c}/#{d}" end)
            }
          end,
        tone_mappers: for(mapper <- Enum.sort(caps.tone_mappers), do: tone_mapper_filter(mapper)),
        cpu_tone_mapping: cpu_tone_mapping,
        filters:
          caps.filters |> Enum.filter(&String.match?(&1, @hardware_filters)) |> Enum.sort(),
        load: load(),
        notes:
          hardware_notes(
            hardware_enabled,
            encoders,
            caps,
            render_device_present,
            cpu_tone_mapping
          )
      }
    end
  end

  defp tone_mapper_filter(:libplacebo), do: "libplacebo"
  defp tone_mapper_filter(:qsv), do: "vpp_qsv"

  defp load do
    methods = Enum.map(NowPlaying.active(), & &1.decision.method)

    %{
      transcodes: Enum.count(methods, &(&1 == :transcode)),
      remuxes: Enum.count(methods, &(&1 == :remux)),
      direct_plays: Enum.count(methods, &(&1 == :direct)),
      max_transcodes: nil,
      max_remuxes: nil
    }
  end

  # What an admin should look at, when transcoding isn't as fast or as complete as it could be.
  defp hardware_notes(hardware_enabled, encoders, caps, render_device_present, cpu_tone_mapping) do
    gpu_video? = Enum.any?(encoders, &(&1.hardware and &1.codec in ~w(h264 hevc av1)))

    [
      !hardware_enabled &&
        "Hardware acceleration is off (transcode.hardware): transcodes use the CPU.",
      (hardware_enabled and !gpu_video?) &&
        "No GPU video encoder works here, so transcodes use the CPU. The server log says why " <>
          "each failed (look for \"unavailable\" when it started).",
      render_device_present == false &&
        "There's no #{caps.vaapi_device}: VA-API and Quick Sync on Linux need it (in a " <>
          "container, pass /dev/dri through).",
      !cpu_tone_mapping &&
        "This ffmpeg has no zscale or tonemap filter, so HDR can't be turned into SDR: HDR " <>
          "files only play where HDR does."
    ]
    |> Enum.filter(&is_binary/1)
  end
end

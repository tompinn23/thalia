defmodule Thalia.Server do
  @moduledoc """
  Server settings and status for the admin pages: settings, the server's
  addresses, who is playing what, and what ffmpeg and the hardware can do.
  See `Thalia.Server.Setting` and `Thalia.Server.Playing`.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; `save_setting/3` returns `{:error, :not_implemented}`.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Server.{Playing, Setting}
  alias Thalia.Stub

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
        tone_mappers: ["tonemap_opencl"], cpu_tone_mapping: true, filters: ["scale_qsv"],
        load: %{transcodes: 0, remuxes: 1, direct_plays: 2, max_transcodes: 2, max_remuxes: 8},
        notes: []
      }
  """
  @type hardware_report :: %{
          ffmpeg: String.t(),
          ffmpeg_version: String.t(),
          hardware_enabled: boolean(),
          windows: boolean(),
          render_device: String.t() | nil,
          render_device_present: boolean(),
          encoders: [%{codec: String.t(), encoder: String.t(), kind: atom(), hardware: boolean()}],
          decoders: [%{device: atom(), formats: [String.t()]}],
          tone_mappers: [String.t()],
          cpu_tone_mapping: boolean(),
          filters: [String.t()],
          load: %{
            transcodes: non_neg_integer(),
            remuxes: non_neg_integer(),
            direct_plays: non_neg_integer(),
            max_transcodes: non_neg_integer(),
            max_remuxes: non_neg_integer()
          },
          notes: [String.t()]
        }

  @doc "Settings in the given groups (`:server`, `:playback`, `:thumbnails`, `:security`)."
  @spec list_settings(Scope.t(), [Setting.group()]) :: [Setting.t()]
  def list_settings(%Scope{} = _scope, _groups), do: Stub.reply([])

  @doc "Saves a setting's value; nil goes back to the default."
  @spec save_setting(Scope.t(), String.t(), String.t() | nil) ::
          {:ok, Setting.t()} | {:error, :not_implemented | :not_found | Ecto.Changeset.t()}
  def save_setting(%Scope{} = _scope, _key, _value), do: Stub.not_implemented()

  @spec system_info(Scope.t()) :: system_info()
  def system_info(%Scope{} = _scope) do
    Stub.reply(%{
      id: "",
      name: "calliope",
      version: to_string(Application.spec(:thalia, :vsn)),
      url: nil,
      endpoints: []
    })
  end

  @doc ~S'Addresses this machine has: `%{url: "http://192.168.1.20:7896", interface_name: "eth0"}`.'
  @spec detected_addresses(Scope.t()) :: [%{url: String.t(), interface_name: String.t()}]
  def detected_addresses(%Scope{} = _scope), do: Stub.reply([])

  @spec now_playing(Scope.t()) :: [Playing.t()]
  def now_playing(%Scope{} = _scope), do: Stub.reply([])

  @doc "What ffmpeg can do here, or nil when not checked yet."
  @spec hardware_report(Scope.t()) :: hardware_report() | nil
  def hardware_report(%Scope{} = _scope), do: Stub.reply(nil)
end

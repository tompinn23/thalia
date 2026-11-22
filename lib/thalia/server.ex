defmodule Thalia.Server do
  @moduledoc """
  Server settings and status for the admin pages: settings, the server's
  addresses, who is playing what, and what ffmpeg and the hardware can do.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; `save_setting/3` returns `{:error, :not_implemented}`.

  A setting is a map:

      %{
        key: "playback.max_transcodes",
        group: :server | :playback | :thumbnails | :security,
        label: "Transcodes at once",
        help: "…",
        type: :string | :integer | :boolean,
        value: "2" | nil,          # nil: the default applies
        default: "2",
        locked: false,             # set by the environment, not editable here
        pending_restart: false
      }

  A now-playing session is:

      %{
        id: "…", username: "ana", title: "Show · S1E2", device: "Firefox on Windows",
        method: :direct | :remux | :transcode, reasons: ["Audio codec dts"],
        state: :playing | :paused, position_ms: 120_000, duration_ms: 2_400_000
      }
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @doc "Settings in the given groups."
  @spec list_settings(Scope.t(), [atom()]) :: [map()]
  def list_settings(%Scope{} = _scope, _groups), do: Stub.reply([])

  @spec save_setting(Scope.t(), String.t(), String.t() | nil) :: {:ok, map()} | {:error, term()}
  def save_setting(%Scope{} = _scope, _key, _value), do: Stub.not_implemented()

  @doc "The server's name, version and the address apps sign in through."
  @spec system_info(Scope.t()) :: %{name: String.t(), version: String.t(), url: String.t() | nil}
  def system_info(%Scope{} = _scope) do
    %{name: "calliope", version: to_string(Application.spec(:thalia, :vsn)), url: nil}
  end

  @doc "Addresses this machine has, as `%{url: \"http://…\", interface: \"eth0\"}`."
  @spec detected_addresses(Scope.t()) :: [map()]
  def detected_addresses(%Scope{} = _scope), do: Stub.reply([])

  @spec now_playing(Scope.t()) :: [map()]
  def now_playing(%Scope{} = _scope), do: Stub.reply([])

  @doc """
  What ffmpeg can do here, or nil when not known yet:

      %{ffmpeg_version: "7.1", hardware_enabled: true,
        encoders: [%{codec: "h264", encoder: "h264_nvenc", hardware: true}],
        load: %{transcodes: 0, max_transcodes: 2}, notes: []}
  """
  @spec hardware_report(Scope.t()) :: map() | nil
  def hardware_report(%Scope{} = _scope), do: Stub.reply(nil)
end

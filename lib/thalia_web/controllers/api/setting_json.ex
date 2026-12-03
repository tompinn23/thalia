defmodule ThaliaWeb.API.SettingJSON do
  @moduledoc "`Thalia.Server.Setting` as the API's `SettingEntry`."

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Server.Setting

  def index(%{settings: settings}), do: Enum.map(settings, &data/1)
  def show(%{setting: setting}), do: data(setting)

  defp data(%Setting{} = s) do
    %{
      key: s.key,
      group: enum(s.group),
      label: s.label,
      help: s.help,
      type: upcase_enum(s.type),
      defaultValue: s.default_value,
      restart: s.restart,
      min: s.min,
      max: s.max,
      value: s.value,
      source: enum(s.source),
      pendingRestart: s.pending_restart
    }
  end
end

defmodule ThaliaWeb.API.SettingController do
  @moduledoc """
  Server settings, for admins (`Thalia.Server.Settings`):

    * `GET /api/v1/settings` (`listSettings`): every setting, in every group
    * `PUT /api/v1/settings/:key` (`setSetting`): `{"value": "..."}`, or null for the default.
      404 for a setting thalia doesn't have, 409 for one locked by the config, 400 for a value
      out of range
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_admin: 2]

  alias Thalia.Server

  action_fallback ThaliaWeb.API.FallbackController

  @groups [:server, :playback, :thumbnails, :security]

  plug :require_admin

  def index(conn, _params),
    do: render(conn, :index, settings: Server.list_settings(conn.assigns.current_scope, @groups))

  def update(conn, %{"key" => key} = params) do
    with {:ok, value} <- value(params),
         {:ok, setting} <- Server.save_setting(conn.assigns.current_scope, key, value) do
      render(conn, :show, setting: setting)
    end
  end

  defp value(%{"value" => value}) when is_binary(value) or is_nil(value), do: {:ok, value}

  defp value(_params),
    do: {:error, {:bad_request, "value is required: a string, or null for the default"}}
end

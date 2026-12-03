defmodule ThaliaWeb.API.SystemController do
  @moduledoc """
  Who this server is, and where:

    * `GET /api/v1/system/info` (`getSystemInfo`): `Thalia.Server.system_info/0`. Needs no
      credentials, so a client can check an address before it signs in.
    * `GET /api/v1/system/addresses` (`listDetectedAddresses`, admins): the machine's addresses
      with the server's port, as suggestions (`Thalia.Server.detected_addresses/1`)
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_admin: 2]

  plug :require_admin when action == :addresses

  def info(conn, _params), do: json(conn, Thalia.Server.system_info())

  def addresses(conn, _params) do
    addresses = Thalia.Server.detected_addresses(conn.assigns.current_scope)
    json(conn, Enum.map(addresses, &%{url: &1.url, interfaceName: &1.interface_name}))
  end
end

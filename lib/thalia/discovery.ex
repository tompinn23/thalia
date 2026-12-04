defmodule Thalia.Discovery do
  @moduledoc """
  Announces the server on the local network over mDNS / DNS-SD (`mdns_lite`), so apps find it
  without an address being typed: service `_calliope._tcp`, named after the server's `name`, on
  the API's port. Its TXT records are `id`, `version` and `url` as `Thalia.Server.system_info/0`
  gives them, and `api` (`/api/v1`). A client asks that for the server's other addresses
  (`endpoints`), to use whichever answers fastest wherever it is.

  `config :thalia, :discovery, enabled: false` turns it off; it's off on Windows, where mdns_lite
  doesn't run (see config/runtime.exs).
  """

  require Logger

  @doc "Starts announcing the server, unless discovery is off."
  @spec announce() :: :ok
  def announce do
    if Keyword.fetch!(Application.fetch_env!(:thalia, :discovery), :enabled) do
      info = Thalia.Server.system_info()

      MdnsLite.add_mdns_service(%{
        id: :thalia,
        instance_name: info.name,
        protocol: "calliope",
        transport: "tcp",
        port: ThaliaWeb.Endpoint.config(:http)[:port],
        txt_payload: %{id: info.id, version: info.version, url: info.url, api: "/api/v1"}
      })
    else
      Logger.info("Not announcing the server on the local network: discovery is off")
    end
  end
end

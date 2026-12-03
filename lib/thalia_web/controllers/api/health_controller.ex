defmodule ThaliaWeb.API.HealthController do
  @moduledoc "`GET /api/health` (`health`): the server is up, for load balancers and monitors."
  use ThaliaWeb, :controller

  def show(conn, _params), do: json(conn, %{status: "ok"})
end

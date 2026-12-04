defmodule ThaliaWeb.Origin do
  @moduledoc """
  LiveView's origin check in production (`check_origin` in config/runtime.exs): a page may open
  the socket when its origin's host is the issuer's or one of `Thalia.Server.endpoints/0`'s.
  Only the host is compared: behind a TLS proxy the page is `https://…:443` while thalia is
  reached over plain HTTP on its own port, and Phoenix checks before any plug could say so.
  """

  @doc "Whether a page at `origin` may connect."
  @spec allowed?(URI.t()) :: boolean()
  def allowed?(%URI{host: host}) do
    hosts =
      for url <- [Thalia.OAuth.issuer() | Thalia.Server.endpoints()], do: URI.parse(url).host

    host in hosts
  end
end

defmodule ThaliaWeb.OAuth.MetadataController do
  @moduledoc """
  Discovery (`/.well-known/*`) and the public keys (`/oauth/jwks`): public,
  and cacheable.
  """
  use ThaliaWeb, :controller

  alias Thalia.OAuth

  def index(conn, _params) do
    render(conn, :show,
      issuer: OAuth.issuer(),
      scopes: Thalia.Apps.scopes(),
      grant_types: Thalia.Apps.grant_types()
    )
  end

  # RFC 7517 names a media type for JWK Sets; json/2 would say application/json.
  def jwks(conn, _params) do
    conn
    |> put_resp_content_type("application/jwk-set+json")
    |> send_resp(200, Jason.encode!(OAuth.Keys.jwks()))
  end
end

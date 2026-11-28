defmodule ThaliaWeb.OAuth.UserinfoController do
  @moduledoc """
  `/oauth/userinfo` (OpenID Connect Core §5.3): who an access token is for.
  The `:bearer` pipeline has checked the token already.
  """
  use ThaliaWeb, :controller

  alias Thalia.Accounts.Scope

  def show(conn, _params) do
    %Scope{user: user} = scope = conn.assigns.current_scope

    if Scope.allows?(scope, "openid") do
      json(conn, %{sub: to_string(user.id), preferred_username: user.username, role: user.role})
    else
      conn
      |> put_resp_header(
        "www-authenticate",
        ~s(Bearer error="insufficient_scope", scope="openid")
      )
      |> put_status(:forbidden)
      |> json(%{error: "insufficient_scope", error_description: "Needs the openid scope"})
    end
  end
end

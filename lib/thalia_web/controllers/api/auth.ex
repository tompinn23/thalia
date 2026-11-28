defmodule ThaliaWeb.API.Auth do
  @moduledoc """
  Authentication for `/api/v1` and `/oauth/userinfo`.

  Two ways in:

    * `Authorization: Bearer <access token>`, from `/oauth/token`: what the
      iOS and TV apps send. `fetch_bearer_scope/2` checks it and assigns a
      `Scope` carrying the token's scopes.
    * the browser's session cookie, for someone signed in to the web UI
      (`fetch_current_scope_for_user`, from `ThaliaWeb.UserAuth`).

  A bearer token wins over the cookie when both are sent, and a bad one is
  refused rather than falling back to the cookie.

  Calliope also requires an `X-CSRF` header on cookie requests that change
  something; add that check when the first non-GET endpoint arrives.
  """
  import Plug.Conn

  alias Thalia.Accounts.Scope
  alias Thalia.OAuth

  @doc """
  If the request has a bearer token, checks it and assigns `:current_scope`
  for its user (replacing any from the cookie). A bad token leaves
  `:current_scope` nil and sets `:bearer_error`, for the 401 to mention.
  """
  def fetch_bearer_scope(conn, _opts) do
    case bearer_token(conn) do
      nil ->
        conn

      token ->
        case OAuth.verify_access_token(token) do
          {:ok, %{user: user, scopes: scopes, client_id: client_id}} ->
            assign(conn, :current_scope, Scope.for_token(user, scopes, client_id))

          :error ->
            conn |> assign(:current_scope, nil) |> assign(:bearer_error, true)
        end
    end
  end

  # The scheme is case-insensitive (RFC 9110 §11.1).
  defp bearer_token(conn) do
    with [header | _] <- get_req_header(conn, "authorization"),
         [_, token] <- Regex.run(~r/\Abearer\s+(\S+)\s*\z/i, header) do
      token
    else
      _ -> nil
    end
  end

  @doc "For `/api/v1`: a 401 in calliope's `Error` shape unless someone is signed in."
  def require_api_user(conn, _opts) do
    case conn.assigns[:current_scope] do
      %Scope{user: %{disabled: false}} ->
        conn

      _ ->
        conn
        |> put_www_authenticate()
        |> put_status(:unauthorized)
        |> Phoenix.Controller.put_view(json: ThaliaWeb.ErrorJSON)
        |> Phoenix.Controller.render(:error, status: 401, title: "Not signed in")
        |> halt()
    end
  end

  @doc "For `/oauth/userinfo`: a 401 in the `OAuthError` shape unless a token was sent."
  def require_bearer(conn, _opts) do
    case conn.assigns[:current_scope] do
      %Scope{scopes: scopes} when is_list(scopes) ->
        conn

      _ ->
        conn
        |> put_www_authenticate()
        |> put_status(:unauthorized)
        |> Phoenix.Controller.json(%{
          error: "invalid_token",
          error_description: "An access token is required"
        })
        |> halt()
    end
  end

  @doc """
  A plug for controllers: refuses (403) a token that lacks `oauth_scope`.

      plug :require_scope, "library:read"
  """
  def require_scope(conn, oauth_scope) do
    if Scope.allows?(conn.assigns.current_scope, oauth_scope) do
      conn
    else
      conn
      |> put_resp_header(
        "www-authenticate",
        ~s(Bearer realm="calliope", error="insufficient_scope", scope="#{oauth_scope}")
      )
      |> put_status(:forbidden)
      |> Phoenix.Controller.put_view(json: ThaliaWeb.ErrorJSON)
      |> Phoenix.Controller.render(:error, status: 403, title: "Needs the #{oauth_scope} scope")
      |> halt()
    end
  end

  # RFC 6750 §3: say how to authenticate, and why a token was refused.
  defp put_www_authenticate(conn) do
    value =
      if conn.assigns[:bearer_error],
        do: ~s(Bearer realm="calliope", error="invalid_token"),
        else: ~s(Bearer realm="calliope")

    put_resp_header(conn, "www-authenticate", value)
  end
end

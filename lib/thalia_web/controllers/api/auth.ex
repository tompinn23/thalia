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
  refused rather than falling back to the cookie. Cookie requests must come
  from Thalia's own pages (`require_same_origin_cookie/2`).
  """
  import Plug.Conn

  alias Thalia.Accounts.Scope
  alias Thalia.{MediaTokens, OAuth}

  @doc """
  If the request has a bearer token, checks it and assigns `:current_scope`
  for its user (replacing any from the cookie). A bad token leaves
  `:current_scope` nil and sets `:bearer_error`, for the 401 to mention.
  """
  def fetch_bearer_scope(conn, _opts) do
    case bearer_token(conn) do
      nil ->
        fetch_media_token_scope(conn)

      token ->
        case OAuth.verify_access_token(token) do
          {:ok, %{user: user, scopes: scopes, client_id: client_id}} ->
            scope = user |> Scope.for_token(scopes, client_id) |> Scope.put_ip(conn.remote_ip)
            assign(conn, :current_scope, scope)

          :error ->
            conn |> assign(:current_scope, nil) |> assign(:bearer_error, true)
        end
    end
  end

  # A media token (?t=, Thalia.MediaTokens) instead of an Authorization header: GET and HEAD
  # of the one session, file or artwork it was issued for, with its grant's scope. It wins over the
  # cookie, and the token is kept (:media_token) for the URLs a playlist lists.
  defp fetch_media_token_scope(%Plug.Conn{query_params: %{"t" => token}} = conn)
       when is_binary(token) do
    grant = MediaTokens.grant_for_path(conn.request_path)

    with true <- conn.method in ["GET", "HEAD"] and grant != nil,
         {:ok, user} <- MediaTokens.authenticate(token, grant) do
      conn
      |> assign(
        :current_scope,
        user |> Scope.for_token([MediaTokens.scope(grant)], nil) |> Scope.put_ip(conn.remote_ip)
      )
      |> assign(:media_token, token)
    else
      _refused -> conn |> assign(:current_scope, nil) |> assign(:bearer_error, true)
    end
  end

  defp fetch_media_token_scope(conn), do: conn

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

  @doc """
  For `/api/v1`, calliope's CSRF defence for a browser signed in by its cookie,
  which goes along with requests other sites start: 403 when the browser says
  another site started it (`Sec-Fetch-Site: cross-site`), or when anything but
  GET/HEAD/OPTIONS lacks `X-CSRF: 1`, a header only same-origin scripts can add.
  A bearer token never rides along like that, so token requests skip this.
  """
  def require_same_origin_cookie(conn, _opts) do
    case conn.assigns[:current_scope] do
      %Scope{scopes: nil} -> check_same_origin(conn)
      _token_scope -> conn
    end
  end

  @safe_methods ~w(GET HEAD OPTIONS)

  defp check_same_origin(conn) do
    cross_site = get_req_header(conn, "sec-fetch-site") == ["cross-site"]
    safe = conn.method in @safe_methods

    if not cross_site and (safe or get_req_header(conn, "x-csrf") == ["1"]) do
      conn
    else
      title =
        "Cookie sign-in needs a same-origin request" <>
          if(safe, do: "", else: " with an X-CSRF: 1 header")

      conn
      |> put_status(:forbidden)
      |> Phoenix.Controller.put_view(json: ThaliaWeb.ErrorJSON)
      |> Phoenix.Controller.render(:error, status: 403, title: title)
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

  @doc """
  A plug for admin endpoints: refuses (403) anyone but an admin, and an admin's token without
  the `admin` scope (`Thalia.Accounts.Scope.admin?/1`).
  """
  def require_admin(conn, _opts) do
    if Scope.admin?(conn.assigns.current_scope) do
      conn
    else
      conn
      |> put_status(:forbidden)
      |> Phoenix.Controller.put_view(json: ThaliaWeb.ErrorJSON)
      |> Phoenix.Controller.render(:error, status: 403, title: "Only admins may do this")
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

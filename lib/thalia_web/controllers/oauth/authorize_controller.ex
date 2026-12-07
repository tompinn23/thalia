defmodule ThaliaWeb.OAuth.AuthorizeController do
  @moduledoc """
  The browser half of OAuth: `/oauth/authorize` and `/oauth/device` (also at `/link`).

  These go through the `:browser` pipeline, for the session cookie, but not
  `:require_authenticated_user`: `/oauth/authorize` decides itself what to do
  when nobody is signed in (`prompt=none` must go back to the app with
  `login_required`, not to the sign-in page).

  Signing in reuses thalia's own page: the request's URL is saved as
  `:user_return_to`, which `ThaliaWeb.UserAuth.log_in_user/3` sends the
  browser back to after a good password. So calliope's `/oauth/pending` and
  `/oauth/resume` aren't needed.
  """
  use ThaliaWeb, :controller

  alias Thalia.OAuth

  def authorize(conn, params), do: handle(conn, params, :ask)

  @doc """
  The consent page's answer. Its hidden fields repeat the original request,
  which is checked again from scratch: nothing in the form is trusted. The
  `:browser` pipeline's CSRF check means only thalia's own page can send it.
  """
  def consent(conn, params) do
    decision = if params["decision"] == "allow", do: :allowed, else: :denied
    handle(conn, Map.drop(params, ["decision", "_csrf_token"]), decision)
  end

  defp handle(conn, params, consent) do
    case OAuth.check_authorize_request(params) do
      {:ok, request} ->
        continue(conn, request, params, consent)

      {:error, {:page, description}} ->
        conn
        |> put_status(:bad_request)
        |> render(:error, page_title: "Can't sign in", description: description)

      {:error, {:redirect, redirect_uri, error, description, state}} ->
        back_to_client(conn, redirect_uri,
          error: error,
          error_description: description,
          state: state
        )
    end
  end

  # consent is :ask (a GET), or the answer from the consent page.
  defp continue(conn, request, params, consent) do
    user = conn.assigns.current_scope && conn.assigns.current_scope.user
    login_after = get_session(conn, :oauth_login_after)
    login_needed? = OAuth.login_needed?(user, request, login_after)
    ask? = consent == :ask and OAuth.consent_needed?(request)

    cond do
      # Ask for the password even if signed in: remember "after now", and
      # come back without prompt=login so this doesn't loop.
      request.prompt == "login" ->
        conn
        |> put_session(:oauth_login_after, System.os_time(:second))
        |> to_login(Map.delete(params, "prompt"))

      login_needed? and request.prompt == "none" ->
        error_to_client(conn, request, "login_required", "Not signed in")

      login_needed? ->
        to_login(conn, params)

      ask? and request.prompt == "none" ->
        error_to_client(conn, request, "consent_required", "The user hasn't allowed this app")

      ask? ->
        render(conn, :consent,
          page_title: "Allow #{request.client.name}?",
          client: request.client,
          user: user,
          grants: OAuth.describe_scopes(request.scopes, user),
          returns_to: returns_to(request.redirect_uri),
          # Hidden fields: the request again, minus prompt=consent so the
          # answer isn't taken for another question.
          params: Map.delete(params, "prompt")
        )

      consent == :denied ->
        error_to_client(conn, request, "access_denied", "The user didn't allow this app")

      true ->
        conn = delete_session(conn, :oauth_login_after)

        case OAuth.issue_code(request, user) do
          {:ok, code} ->
            back_to_client(conn, request.redirect_uri, code: code, state: request.state)

          {:error, error, description} ->
            error_to_client(conn, request, error, description)
        end
    end
  end

  defp error_to_client(conn, request, error, description) do
    back_to_client(conn, request.redirect_uri,
      error: error,
      error_description: description,
      state: request.state
    )
  end

  # Shown on the consent page, so someone can spot an app returning
  # somewhere odd: the host, or an app's own scheme.
  defp returns_to(redirect_uri) do
    case URI.parse(redirect_uri) do
      %URI{host: host} when host not in [nil, ""] -> host
      %URI{scheme: scheme} -> scheme <> ":"
    end
  end

  defp to_login(conn, query_params) do
    conn
    |> put_session(:user_return_to, current_path(conn, query_params))
    |> redirect(to: ~p"/users/log-in")
  end

  # Adds the answer to the redirect URI's own query (it may have one), plus
  # iss (RFC 9207) so the app can tell which server answered.
  defp back_to_client(conn, redirect_uri, params) do
    uri = URI.parse(redirect_uri)

    query =
      URI.decode_query(uri.query || "")
      |> Map.merge(for {k, v} <- params, v != nil, into: %{}, do: {to_string(k), v})
      |> Map.put("iss", OAuth.issuer())

    redirect(conn, external: URI.to_string(%{uri | query: URI.encode_query(query)}))
  end

  @doc """
  `/oauth/device`, the `verification_uri`, and its shorter aliases `/link` and
  `/link/:user_code`: on to `/connect`, keeping the code (from the path or
  `?user_code=`) so a scanned QR code arrives with it filled in.
  """
  def device(conn, %{"user_code" => user_code}) when is_binary(user_code) and user_code != "",
    do: redirect(conn, to: ~p"/connect?#{[user_code: user_code]}")

  def device(conn, _params), do: redirect(conn, to: ~p"/connect")
end

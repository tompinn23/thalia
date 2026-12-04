defmodule Thalia.OAuth do
  @moduledoc """
  thalia's OAuth 2.0 / OpenID Connect server: the authorization code flow
  with PKCE (RFC 7636), refresh tokens that rotate, and the device flow
  (RFC 8628). Public clients only: no client secrets.

  The web layer (`ThaliaWeb.OAuth.*`) parses requests and renders responses;
  everything that decides goes through here.

  ## Errors

  Functions that answer a client return `{:error, error, description}`, where
  `error` is an OAuth error code (RFC 6749 §5.2), like "invalid_grant".
  "invalid_client" is the only one sent as a 401; the rest are 400s.

  ## Tokens

    * **access token**: an RS256 JWT (RFC 9068, `typ: at+jwt`) for the API,
      valid for an hour. Checked without the database apart from its key and
      its user: see `verify_access_token/1`.
    * **refresh token**: random and opaque; only its hash is stored. Replaced
      on every use. Seeing a replaced one again means it was copied, so the
      whole family (that device's sign-in) is revoked.
    * **id_token**: with the `openid` scope, a JWT (`typ: JWT`) saying who
      signed in, for the client (`aud` is its client_id).
  """

  import Ecto.Query

  require Logger

  alias Thalia.Accounts.User
  alias Thalia.Apps
  alias Thalia.Apps.Client
  alias Thalia.OAuth.{AuthorizationCode, DeviceCode, JWT, Keys, RefreshToken}
  alias Thalia.Repo
  alias Thalia.Security

  # Protocol rules, not settings, so they live here rather than in config.
  @code_ttl 60
  @device_code_ttl 600
  @device_interval 5
  @access_token_ttl 3600
  @refresh_token_ttl 60 * 60 * 24 * 90

  @device_grant "urn:ietf:params:oauth:grant-type:device_code"
  @user_scopes ~w(openid profile library:read playback)

  # Device codes leave out vowels, so they can't spell words, and letters
  # that look like digits (RFC 8628 §6.1).
  @user_code_alphabet ~c"BCDFGHJKLMNPQRSTVWXZ0123456789"

  @doc "The issuer: this server's public URL, as it goes in `iss`."
  def issuer, do: Application.fetch_env!(:thalia, ThaliaWeb.OAuth)[:issuer]

  def access_token_ttl, do: @access_token_ttl

  @doc "The scopes a user's role allows: an admin everything, a user the basics."
  @spec role_scopes(User.t()) :: [String.t()]
  def role_scopes(%User{role: "admin"}), do: Apps.scopes()
  def role_scopes(%User{}), do: @user_scopes

  ## Authorization code flow: /oauth/authorize

  @doc """
  Checks the query of an `/oauth/authorize` request. Returns:

    * `{:ok, request}`: a map of `client`, `redirect_uri`, `scopes`, `state`,
      `nonce`, `code_challenge`, `prompt` and `max_age`.
    * `{:error, {:page, description}}`: the client or redirect URI is wrong.
      Show a page: redirecting to an unchecked address would make thalia an
      open redirector, and could hand errors to an attacker's site.
    * `{:error, {:redirect, redirect_uri, error, description, state}}`:
      anything else wrong is sent back to the (checked) redirect URI.
  """
  def check_authorize_request(params) do
    with {:ok, client} <- authorize_client(params["client_id"]),
         {:ok, redirect_uri} <- pick_redirect_uri(client, params["redirect_uri"]) do
      case check_authorize_params(client, params) do
        {:ok, scopes} ->
          {:ok,
           %{
             client: client,
             redirect_uri: redirect_uri,
             scopes: scopes,
             state: params["state"],
             nonce: params["nonce"],
             code_challenge: params["code_challenge"],
             prompt: params["prompt"],
             max_age: parse_max_age(params["max_age"])
           }}

        {:error, error, description} ->
          {:error, {:redirect, redirect_uri, error, description, params["state"]}}
      end
    end
  end

  defp authorize_client(client_id) do
    case Apps.get_client(client_id) do
      %Client{} = client -> {:ok, client}
      nil -> {:error, {:page, "This app isn't registered with this server."}}
    end
  end

  # Exactly one of the client's, character for character, except that a
  # loopback URI may use any port (see redirect_uri_matches?/2). Left out,
  # the client's only one (if it has exactly one).
  defp pick_redirect_uri(%Client{redirect_uris: [only]}, nil), do: {:ok, only}

  defp pick_redirect_uri(%Client{redirect_uris: uris}, uri) when is_binary(uri) do
    if Enum.any?(uris, &redirect_uri_matches?(&1, uri)),
      do: {:ok, uri},
      else: {:error, {:page, "This app asked to return to an address it didn't register."}}
  end

  defp pick_redirect_uri(_client, _uri),
    do: {:error, {:page, "This app didn't say where to return to."}}

  @loopback_hosts ["localhost", "127.0.0.1", "::1"]

  @doc """
  Whether `requested` is allowed by the `registered` redirect URI: the same
  string, or, for `http` to this machine, the same apart from the port.

  Native apps catch the redirect with a listener on a port the OS picks
  when they start, so the port can't be registered in advance (RFC 8252
  §7.3). Everything else (scheme, host, path, query) must still match, so
  `127.0.0.1` and `localhost` aren't interchangeable.
  """
  @spec redirect_uri_matches?(String.t(), String.t()) :: boolean()
  def redirect_uri_matches?(registered, registered), do: true

  def redirect_uri_matches?(registered, requested) do
    with {:ok, %URI{scheme: "http", host: host} = reg} when host in @loopback_hosts <-
           URI.new(registered),
         {:ok, %URI{} = req} <- URI.new(requested) do
      %{reg | port: nil, authority: nil} == %{req | port: nil, authority: nil}
    else
      _ -> false
    end
  end

  defp check_authorize_params(client, params) do
    cond do
      "authorization_code" not in client.grant_types ->
        {:error, "unauthorized_client", "This client may not use the sign-in page"}

      params["response_type"] != "code" ->
        {:error, "unsupported_response_type", "response_type must be code"}

      params["code_challenge_method"] != "S256" ->
        {:error, "invalid_request", "PKCE is required, with code_challenge_method S256"}

      # base64url of a SHA-256 hash is always 43 characters.
      not (is_binary(params["code_challenge"]) and
               params["code_challenge"] =~ ~r/\A[A-Za-z0-9_-]{43}\z/) ->
        {:error, "invalid_request", "code_challenge must be base64url(SHA-256(code_verifier))"}

      true ->
        requested_scopes(client, params["scope"])
    end
  end

  defp parse_max_age(nil), do: nil

  defp parse_max_age(value) do
    case Integer.parse(value) do
      {seconds, ""} when seconds >= 0 -> seconds
      _ -> nil
    end
  end

  @doc """
  Whether the browser must sign in (again) before a code is issued: nobody
  is signed in, the password was typed longer ago than `max_age`, or before
  `login_after` (unix seconds; set for `prompt=login`).
  """
  @spec login_needed?(User.t() | nil, map(), integer() | nil) :: boolean()
  def login_needed?(nil, _request, _login_after), do: true

  def login_needed?(%User{} = user, request, login_after) do
    authenticated = if user.authenticated_at, do: DateTime.to_unix(user.authenticated_at), else: 0
    now = System.os_time(:second)

    (request.max_age != nil and now - authenticated > request.max_age) or
      (login_after != nil and authenticated < login_after)
  end

  @doc """
  Whether to ask the user before issuing a code. Apps registered by an admin
  always ask; calliope's own built-in apps don't (they're part of this
  server), unless the request has `prompt=consent`.

  Nothing is remembered between sign-ins yet: an app that asks, asks every
  time. Remembering would need a table of (user, client, scopes) grants.
  """
  @spec consent_needed?(map()) :: boolean()
  def consent_needed?(%{client: client, prompt: prompt}),
    do: not client.built_in or prompt == "consent"

  @scope_descriptions %{
    "openid" => "Know it's you",
    "profile" => "See your username and role",
    "library:read" => "Browse your libraries",
    "playback" => "Play",
    "library:manage" => "Manage libraries",
    "admin" => "Administer this server"
  }

  @doc """
  What `scopes` will let an app do, in words, for the consent page and
  `/connect`. Only the ones `user`'s role allows, since those are all
  they'll get.
  """
  @spec describe_scopes([String.t()], User.t()) :: [String.t()]
  def describe_scopes(scopes, %User{} = user) do
    allowed = role_scopes(user)

    for s <- scopes,
        s in allowed,
        Map.has_key?(@scope_descriptions, s),
        do: @scope_descriptions[s]
  end

  @doc """
  Issues a code for a checked request and the signed-in user. The user gets
  the scopes asked for that both the client and their role allow.
  """
  @spec issue_code(map(), User.t()) :: {:ok, String.t()} | {:error, String.t(), String.t()}
  def issue_code(request, %User{} = user) do
    scopes = Enum.filter(request.scopes, &(&1 in role_scopes(user)))

    cond do
      user.disabled ->
        {:error, "access_denied", "This account is switched off"}

      scopes == [] ->
        {:error, "access_denied", "This account may not have any of the scopes asked for"}

      true ->
        {code, hash} = new_secret()
        now = DateTime.utc_now(:second)

        Repo.insert!(%AuthorizationCode{
          code_hash: hash,
          client_id: request.client.client_id,
          user_id: user.id,
          redirect_uri: request.redirect_uri,
          code_challenge: request.code_challenge,
          scopes: scopes,
          nonce: request.nonce,
          auth_time: auth_time(user),
          expires_at: DateTime.add(now, @code_ttl)
        })

        {:ok, code}
    end
  end

  ## /oauth/token

  @doc """
  Answers a `/oauth/token` request (its form params) with tokens or an error.
  `user_agent` is remembered with refresh tokens, for the Devices pages; `ip`, the client's
  address, goes in the audit log with a replayed code or a reused refresh token.
  """
  @spec token(map(), String.t() | nil, :inet.ip_address() | nil) ::
          {:ok, map()} | {:error, String.t(), String.t()}
  def token(params, user_agent, ip) do
    grant_type = params["grant_type"]

    with {:ok, client} <- token_client(params["client_id"]),
         :ok <- check_grant(client, grant_type) do
      grant(grant_type, client, params, user_agent, ip)
    end
  end

  defp token_client(client_id) do
    case Apps.get_client(client_id) do
      %Client{} = client -> {:ok, client}
      nil -> {:error, "invalid_client", "Unknown client_id"}
    end
  end

  defp check_grant(client, grant_type) do
    cond do
      grant_type not in Apps.grant_types() ->
        {:error, "unsupported_grant_type", "Unknown grant_type"}

      grant_type not in client.grant_types ->
        {:error, "unauthorized_client", "This client may not use #{grant_type}"}

      true ->
        :ok
    end
  end

  # The code is claimed (used_at set) before anything else is checked, in
  # one UPDATE ... WHERE used_at IS NULL, so two requests racing with the
  # same code can't both win. The loser, or anyone using it later, is a
  # replay: RFC 6749 §4.1.2 says to revoke what the code gave out.
  defp grant("authorization_code", client, params, user_agent, ip) do
    family_id = new_id()

    with {:ok, code} <- find_by_hash(AuthorizationCode, :code_hash, params["code"]),
         :ok <- same_client(code, client),
         :ok <- claim_code(code, family_id, ip),
         :ok <- not_expired(code.expires_at, "invalid_grant", "The code has expired"),
         :ok <- check_redirect_uri(code, client, params["redirect_uri"]),
         :ok <- check_pkce(params["code_verifier"], code.code_challenge),
         {:ok, user} <- active_user(code.user_id) do
      {:ok,
       issue_tokens(client, user, code.scopes,
         auth_time: code.auth_time,
         nonce: code.nonce,
         family_id: family_id,
         user_agent: user_agent
       )}
    end
  end

  defp grant("refresh_token", client, params, user_agent, ip) do
    with {:ok, token} <- find_by_hash(RefreshToken, :token_hash, params["refresh_token"]),
         :ok <- same_client(token, client),
         :ok <- usable_refresh_token(token, ip),
         {:ok, user} <- active_user(token.user_id, token.family_id),
         {:ok, scopes} <- narrow_scopes(token.scopes, params["scope"]),
         :ok <- claim_refresh_token(token, ip) do
      # Re-check against the role: an admin made a user since the sign-in
      # loses admin scopes at the next refresh.
      scopes = Enum.filter(scopes, &(&1 in role_scopes(user)))

      {:ok,
       issue_tokens(client, user, scopes,
         auth_time: token.auth_time,
         family_id: token.family_id,
         user_agent: user_agent || token.user_agent
       )}
    end
  end

  defp grant(@device_grant, client, params, user_agent, _ip) do
    with {:ok, device} <- find_by_hash(DeviceCode, :device_code_hash, params["device_code"]),
         :ok <- same_client(device, client),
         :ok <- if(device.used_at, do: {:error, "invalid_grant", "Already used"}, else: :ok),
         :ok <- not_expired(device.expires_at, "expired_token", "The code has expired"),
         :ok <- check_poll_rate(device),
         :ok <- device_status(device),
         :ok <- claim_device_code(device),
         {:ok, user} <- active_user(device.user_id) do
      {:ok,
       issue_tokens(client, user, device.scopes,
         auth_time: device.auth_time,
         family_id: new_id(),
         user_agent: user_agent
       )}
    end
  end

  defp same_client(%{client_id: id}, %Client{client_id: id}), do: :ok
  defp same_client(_row, _client), do: {:error, "invalid_grant", "Issued to another client"}

  defp claim_code(code, family_id, ip) do
    query = from c in AuthorizationCode, where: c.id == ^code.id and is_nil(c.used_at)

    case Repo.update_all(query, set: [used_at: DateTime.utc_now(:second), family_id: family_id]) do
      {1, _} ->
        :ok

      {0, _} ->
        Logger.warning("OAuth: authorization code replayed (user #{code.user_id})")
        if code.family_id, do: revoke_family(code.family_id)

        Security.record("code_replayed",
          user: Repo.get(User, code.user_id),
          ip: ip,
          detail: "client #{code.client_id}"
        )

        {:error, "invalid_grant", "The code has been used already"}
    end
  end

  # When the client gave redirect_uri at /oauth/authorize it must repeat it.
  # We don't record whether it did, so leaving it out is allowed only when
  # the client has just one (the one /authorize would have picked).
  defp check_redirect_uri(code, client, uri) do
    cond do
      uri == code.redirect_uri -> :ok
      uri == nil and client.redirect_uris == [code.redirect_uri] -> :ok
      true -> {:error, "invalid_grant", "redirect_uri doesn't match"}
    end
  end

  @doc """
  PKCE (RFC 7636): the verifier hashed must equal the challenge the client
  sent to `/oauth/authorize`. Only S256, never `plain`.
  """
  @spec check_pkce(String.t() | nil, String.t()) :: :ok | {:error, String.t(), String.t()}
  def check_pkce(verifier, challenge) when is_binary(verifier) do
    computed = Base.url_encode64(:crypto.hash(:sha256, verifier), padding: false)

    if verifier =~ ~r/\A[A-Za-z0-9._~-]{43,128}\z/ and
         Plug.Crypto.secure_compare(computed, challenge) do
      :ok
    else
      {:error, "invalid_grant", "code_verifier doesn't match the code_challenge"}
    end
  end

  def check_pkce(_verifier, _challenge),
    do: {:error, "invalid_request", "code_verifier is required"}

  defp usable_refresh_token(token, ip) do
    cond do
      token.revoked_at ->
        {:error, "invalid_grant", "The refresh token has been revoked"}

      token.replaced_at ->
        Logger.warning("OAuth: refresh token reused, revoking family #{token.family_id}")
        revoke_family(token.family_id)
        record_reuse(token, ip)
        {:error, "invalid_grant", "The refresh token has been used already"}

      true ->
        not_expired(token.expires_at, "invalid_grant", "The refresh token has expired")
    end
  end

  # Same race-proof claim as codes: two refreshes with one token can't both win.
  defp claim_refresh_token(token, ip) do
    query = from t in RefreshToken, where: t.id == ^token.id and is_nil(t.replaced_at)

    case Repo.update_all(query, set: [replaced_at: DateTime.utc_now(:second)]) do
      {1, _} ->
        :ok

      {0, _} ->
        revoke_family(token.family_id)
        record_reuse(token, ip)
        {:error, "invalid_grant", "The refresh token has been used already"}
    end
  end

  # A used refresh token sent again: a copy got out, or two refreshes raced. Its device is
  # signed out either way.
  defp record_reuse(token, ip) do
    Security.record("refresh_token_reused",
      user: Repo.get(User, token.user_id),
      ip: ip,
      detail: "client #{token.client_id}, device signed out"
    )
  end

  # On a refresh a client may ask for less than it has, never more.
  defp narrow_scopes(granted, nil), do: {:ok, granted}

  defp narrow_scopes(granted, scope) do
    requested = String.split(scope)

    if requested != [] and Enum.all?(requested, &(&1 in granted)),
      do: {:ok, requested},
      else: {:error, "invalid_scope", "Can only ask for scopes already granted"}
  end

  # RFC 8628 §3.5: a device polling faster than its interval is told to slow
  # down, and the interval grows by 5 seconds.
  defp check_poll_rate(device) do
    now = DateTime.utc_now(:second)

    too_fast? =
      device.last_polled_at != nil and
        DateTime.diff(now, device.last_polled_at) < device.interval

    changes =
      if too_fast?,
        do: [last_polled_at: now, interval: device.interval + 5],
        else: [last_polled_at: now]

    Repo.update_all(from(d in DeviceCode, where: d.id == ^device.id), set: changes)

    if too_fast?,
      do: {:error, "slow_down", "Polling too fast; wait #{device.interval + 5} seconds"},
      else: :ok
  end

  defp device_status(%DeviceCode{status: "approved"}), do: :ok
  defp device_status(%DeviceCode{status: "denied"}), do: {:error, "access_denied", "Denied"}

  defp device_status(_device),
    do: {:error, "authorization_pending", "Waiting for someone to enter the code"}

  defp claim_device_code(device) do
    query = from d in DeviceCode, where: d.id == ^device.id and is_nil(d.used_at)

    case Repo.update_all(query, set: [used_at: DateTime.utc_now(:second)]) do
      {1, _} -> :ok
      {0, _} -> {:error, "invalid_grant", "Already used"}
    end
  end

  # A user switched off since signing in gets nothing more; with a family,
  # that device's sign-in is revoked too.
  defp active_user(user_id, family_id \\ nil) do
    case Repo.get(User, user_id) do
      %User{disabled: false} = user ->
        {:ok, user}

      _ ->
        if family_id, do: revoke_family(family_id)
        {:error, "invalid_grant", "This account is switched off"}
    end
  end

  defp issue_tokens(client, user, scopes, opts) do
    now = System.os_time(:second)
    {kid, key} = Keys.signing_key()
    scope = Enum.join(scopes, " ")

    access_token =
      JWT.sign(
        %{
          "iss" => issuer(),
          "sub" => to_string(user.id),
          # RFC 9068: the audience is the API (this server), and client_id
          # says which app the token was issued to.
          "aud" => issuer(),
          "client_id" => client.client_id,
          "scope" => scope,
          "iat" => now,
          "exp" => now + @access_token_ttl,
          "jti" => new_id()
        },
        "at+jwt",
        kid,
        key
      )

    %{
      access_token: access_token,
      token_type: "Bearer",
      expires_in: @access_token_ttl,
      scope: scope
    }
    |> put_refresh_token(client, user, scopes, opts)
    |> put_id_token(client, user, scopes, opts, {kid, key}, now)
  end

  defp put_refresh_token(response, client, user, scopes, opts) do
    if "refresh_token" in client.grant_types do
      {token, hash} = new_secret()
      now = DateTime.utc_now(:second)

      Repo.insert!(%RefreshToken{
        token_hash: hash,
        family_id: Keyword.fetch!(opts, :family_id),
        client_id: client.client_id,
        user_id: user.id,
        scopes: scopes,
        auth_time: Keyword.fetch!(opts, :auth_time),
        user_agent: opts[:user_agent] && String.slice(opts[:user_agent], 0, 255),
        last_used_at: now,
        expires_at: DateTime.add(now, @refresh_token_ttl)
      })

      Map.put(response, :refresh_token, token)
    else
      response
    end
  end

  defp put_id_token(response, client, user, scopes, opts, {kid, key}, now) do
    if "openid" in scopes do
      claims =
        %{
          "iss" => issuer(),
          "sub" => to_string(user.id),
          "aud" => client.client_id,
          "iat" => now,
          "exp" => now + @access_token_ttl,
          "auth_time" => DateTime.to_unix(Keyword.fetch!(opts, :auth_time))
        }
        |> maybe_put("nonce", opts[:nonce])
        |> Map.merge(profile_claims(user, scopes))

      Map.put(response, :id_token, JWT.sign(claims, "JWT", kid, key))
    else
      response
    end
  end

  defp profile_claims(user, scopes) do
    if "profile" in scopes,
      do: %{"preferred_username" => user.username, "role" => user.role},
      else: %{}
  end

  ## Device flow: /oauth/device_authorization and /connect

  @doc """
  Starts the device flow for a client (RFC 8628 §3.1). Returns what the
  device shows: the device code (to poll with), the user code (to type) and
  how long it lasts.

  The page to type the code at is on the address the device asked at (`host`, the request's),
  when that's one of `Thalia.Server.endpoints/0`: a phone beside it can likely reach it too.
  Otherwise, or when the Host header names somewhere else, it's on the issuer.
  """
  @spec start_device(map(), String.t()) :: {:ok, map()} | {:error, String.t(), String.t()}
  def start_device(params, host) do
    with {:ok, client} <- token_client(params["client_id"]),
         :ok <- check_grant(client, @device_grant),
         {:ok, scopes} <- requested_scopes(client, params["scope"]) do
      {device_code, hash} = new_secret()
      user_code = insert_device_code!(client, scopes, hash)
      base = Enum.find(Thalia.Server.endpoints(), issuer(), &(URI.parse(&1).host == host))
      verification_uri = base <> "/oauth/device"

      {:ok,
       %{
         device_code: device_code,
         user_code: user_code,
         verification_uri: verification_uri,
         verification_uri_complete:
           verification_uri <> "?" <> URI.encode_query(user_code: user_code),
         expires_in: @device_code_ttl,
         interval: @device_interval
       }}
    end
  end

  # User codes are short, so two could collide: try again with a new one.
  defp insert_device_code!(client, scopes, hash, attempts \\ 3) do
    user_code = new_user_code()

    result =
      %DeviceCode{
        device_code_hash: hash,
        user_code: user_code,
        client_id: client.client_id,
        scopes: scopes,
        interval: @device_interval,
        expires_at: DateTime.add(DateTime.utc_now(:second), @device_code_ttl)
      }
      |> Ecto.Changeset.change()
      |> Ecto.Changeset.unique_constraint(:user_code)
      |> Repo.insert()

    case result do
      {:ok, _} -> user_code
      {:error, _} when attempts > 1 -> insert_device_code!(client, scopes, hash, attempts - 1)
    end
  end

  @doc """
  The pending, unexpired request for a typed code (any case, with or without
  the dash), with its client preloaded; or nil.
  """
  @spec get_pending_device(String.t()) :: DeviceCode.t() | nil
  def get_pending_device(user_code) do
    now = DateTime.utc_now()

    with code when is_binary(code) <- normalize_user_code(user_code) do
      Repo.one(
        from d in DeviceCode,
          where: d.user_code == ^code and d.status == "pending" and d.expires_at > ^now,
          preload: :client
      )
    end
  end

  @doc """
  Approves or denies a pending device code for `user`. Approving grants the
  scopes asked for that the user's role allows.
  """
  @spec decide_device(User.t(), String.t(), boolean()) :: :ok | {:error, :not_found | :disabled}
  def decide_device(%User{} = user, user_code, approve?) do
    with %DeviceCode{} = device <- get_pending_device(user_code) || {:error, :not_found},
         :ok <- if(user.disabled, do: {:error, :disabled}, else: :ok) do
      changes =
        if approve? do
          [
            status: "approved",
            user_id: user.id,
            auth_time: auth_time(user),
            scopes: Enum.filter(device.scopes, &(&1 in role_scopes(user)))
          ]
        else
          [status: "denied", user_id: user.id]
        end

      # WHERE status = pending: if two people approve at once, one wins.
      query = from d in DeviceCode, where: d.id == ^device.id and d.status == "pending"

      case Repo.update_all(query, set: changes) do
        {1, _} -> :ok
        {0, _} -> {:error, :not_found}
      end
    end
  end

  @doc ~S(Tidies a typed code: "bcdf ghjk" becomes "BCDF-GHJK". nil if it can't be one.)
  def normalize_user_code(input) when is_binary(input) do
    letters =
      input
      |> String.upcase()
      |> String.to_charlist()
      |> Enum.filter(&(&1 in @user_code_alphabet))

    case letters do
      [_, _, _, _, _, _, _, _] -> "#{Enum.take(letters, 4)}-#{Enum.drop(letters, 4)}"
      _ -> nil
    end
  end

  def normalize_user_code(_input), do: nil

  # 8 letters from 20: about 2.6e10 codes. Bytes of 240 and up are thrown
  # away so each letter is equally likely (256 isn't a multiple of 20).
  defp new_user_code do
    letters =
      Stream.repeatedly(fn -> :crypto.strong_rand_bytes(1) end)
      |> Stream.map(fn <<byte>> -> byte end)
      |> Stream.filter(&(&1 < 240))
      |> Stream.map(&Enum.at(@user_code_alphabet, rem(&1, 20)))
      |> Enum.take(8)

    "#{Enum.take(letters, 4)}-#{Enum.drop(letters, 4)}"
  end

  ## /oauth/revoke

  @doc """
  Revokes a refresh token and the rest of its family (RFC 7009). Unknown
  tokens are fine: the answer is the same, so it can't be used to test
  whether a token exists. Access tokens can't be recalled; they expire.
  """
  @spec revoke(map()) :: :ok | {:error, String.t(), String.t()}
  def revoke(params) do
    with {:ok, client} <- token_client(params["client_id"]) do
      case find_by_hash(RefreshToken, :token_hash, params["token"]) do
        {:ok, %RefreshToken{client_id: id} = token} when id == client.client_id ->
          revoke_family(token.family_id)

        _ ->
          :ok
      end
    end
  end

  @doc "Revokes every refresh token in a family: signs that device out."
  def revoke_family(family_id) do
    now = DateTime.utc_now(:second)

    Repo.update_all(
      from(t in RefreshToken, where: t.family_id == ^family_id and is_nil(t.revoked_at)),
      set: [revoked_at: now]
    )

    :ok
  end

  ## Access tokens

  @doc """
  Checks a bearer access token: signature (by its `kid`), `typ` at+jwt (so
  an id_token can't be used as one), issuer, audience and expiry; then that
  its user exists and isn't switched off. Returns the user, the token's
  scopes and the client it was issued to.
  """
  @spec verify_access_token(String.t()) ::
          {:ok, %{user: User.t(), scopes: [String.t()], client_id: String.t()}} | :error
  def verify_access_token(token) do
    iss = issuer()
    now = System.os_time(:second)

    with {:ok, claims} <- JWT.verify(token, "at+jwt", &Keys.public_key/1),
         %{"iss" => ^iss, "aud" => ^iss, "exp" => exp, "sub" => sub} when is_integer(exp) <-
           claims,
         true <- exp > now,
         {user_id, ""} <- Integer.parse(sub),
         %User{disabled: false} = user <- Repo.get(User, user_id) do
      {:ok,
       %{user: user, scopes: String.split(claims["scope"] || ""), client_id: claims["client_id"]}}
    else
      _ -> :error
    end
  end

  ## Helpers

  # Space-separated scopes, all of which the client may have. Left out:
  # everything the client may have.
  defp requested_scopes(client, nil), do: {:ok, client.scopes}

  defp requested_scopes(client, scope) when is_binary(scope) do
    case String.split(scope) do
      [] ->
        {:ok, client.scopes}

      scopes ->
        if Enum.all?(scopes, &(&1 in client.scopes)),
          do: {:ok, Enum.uniq(scopes)},
          else: {:error, "invalid_scope", "This client may not ask for some of those scopes"}
    end
  end

  defp requested_scopes(_client, _scope), do: {:error, "invalid_scope", "Bad scope"}

  # A random secret to hand out and the hash to store, like UserToken: a
  # leaked database can't be used to sign in.
  defp new_secret do
    secret = Base.url_encode64(:crypto.strong_rand_bytes(32), padding: false)
    {secret, hash(secret)}
  end

  defp hash(secret), do: :crypto.hash(:sha256, secret)

  defp new_id, do: Base.url_encode64(:crypto.strong_rand_bytes(16), padding: false)

  defp find_by_hash(schema, field, secret) when is_binary(secret) and secret != "" do
    case Repo.get_by(schema, [{field, hash(secret)}]) do
      nil -> {:error, "invalid_grant", "Unknown or invalid"}
      row -> {:ok, row}
    end
  end

  defp find_by_hash(_schema, _field, _secret),
    do: {:error, "invalid_request", "A required parameter is missing"}

  defp not_expired(expires_at, error, description) do
    if DateTime.compare(expires_at, DateTime.utc_now()) == :gt,
      do: :ok,
      else: {:error, error, description}
  end

  # When the user last typed their password (for the id_token's auth_time).
  defp auth_time(%User{authenticated_at: %DateTime{} = at}), do: DateTime.truncate(at, :second)
  defp auth_time(%User{}), do: DateTime.utc_now(:second)

  defp maybe_put(map, _key, nil), do: map
  defp maybe_put(map, key, value), do: Map.put(map, key, value)
end

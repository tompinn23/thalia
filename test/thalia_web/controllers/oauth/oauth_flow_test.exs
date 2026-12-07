defmodule ThaliaWeb.OAuth.FlowTest do
  @moduledoc """
  The OAuth endpoints end to end, the way calliope's apps use them.
  """
  use ThaliaWeb.ConnCase

  # Replays and reuse are logged as warnings; they are expected here.
  @moduletag :capture_log

  import Ecto.Query
  import Thalia.AccountsFixtures
  import ThaliaWeb.OpenAPI

  alias Thalia.OAuth.{DeviceCode, RefreshToken}
  alias Thalia.Repo

  @ios "3b0e6a8e-4c1f-4e5a-9a3d-1f2b7c9d0e11"
  @tv "8d4c2b1a-7e6f-4a3b-8c2d-5e9f0a1b2c22"
  @redirect "org.yonside.calliope://oauth/callback"
  @device_grant "urn:ietf:params:oauth:grant-type:device_code"

  # RFC 7636 Appendix B.
  @verifier "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"
  @challenge "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"

  # The built-in clients aren't made here: the app makes them as it starts (Thalia.Application),
  # as it does on a server that never ran the seeds.

  defp authorize_params(extra \\ %{}) do
    Map.merge(
      %{
        "response_type" => "code",
        "client_id" => @ios,
        "redirect_uri" => @redirect,
        "scope" => "openid profile library:read playback",
        "state" => "xyz",
        "nonce" => "n-0S6",
        "code_challenge" => @challenge,
        "code_challenge_method" => "S256"
      },
      extra
    )
  end

  defp redirect_query(conn) do
    location = redirected_to(conn)
    assert String.starts_with?(location, @redirect)
    URI.decode_query(URI.parse(location).query)
  end

  # A code from /oauth/authorize for a signed-in user.
  defp code_for(user, extra \\ %{}) do
    conn = build_conn() |> log_in_user(user) |> get(~p"/oauth/authorize", authorize_params(extra))
    %{"code" => code} = redirect_query(conn)
    code
  end

  defp exchange(code, verifier \\ @verifier) do
    post(build_conn(), ~p"/oauth/token", %{
      "grant_type" => "authorization_code",
      "client_id" => @ios,
      "code" => code,
      "redirect_uri" => @redirect,
      "code_verifier" => verifier
    })
  end

  defp sign_in(user, extra \\ %{}),
    do: user |> code_for(extra) |> exchange() |> json_response(200)

  defp refresh(token) do
    post(build_conn(), ~p"/oauth/token", %{
      "grant_type" => "refresh_token",
      "client_id" => @ios,
      "refresh_token" => token
    })
  end

  defp with_token(token), do: put_req_header(build_conn(), "authorization", "Bearer " <> token)

  describe "discovery and keys" do
    test "the metadata matches the spec", %{conn: conn} do
      conn = get(conn, ~p"/.well-known/openid-configuration")
      json = json_response(conn, 200)
      assert_schema(json, "ServerMetadata")
      assert json["code_challenge_methods_supported"] == ["S256"]
      assert get_resp_header(conn, "cache-control") == ["public, max-age=300"]
    end

    test "jwks publishes the public key that verifies issued tokens" do
      %{"access_token" => token} = sign_in(user_fixture())

      conn = get(build_conn(), ~p"/oauth/jwks")
      assert ["application/jwk-set+json" <> _] = get_resp_header(conn, "content-type")
      %{"keys" => [jwk]} = Jason.decode!(conn.resp_body)
      refute Map.has_key?(jwk, "d"), "the private exponent must not be published"

      assert {true, _, _} = JOSE.JWT.verify_strict(JOSE.JWK.from_map(jwk), ["RS256"], token)
    end
  end

  describe "GET /oauth/authorize" do
    test "shows a page, never a redirect, for a bad client or redirect URI", %{conn: conn} do
      conn1 = get(conn, ~p"/oauth/authorize", authorize_params(%{"client_id" => "nope"}))
      assert html_response(conn1, 400)

      conn2 =
        get(
          conn,
          ~p"/oauth/authorize",
          authorize_params(%{"redirect_uri" => "https://evil.example"})
        )

      assert html_response(conn2, 400)
    end

    test "sends other errors back to the app, with state and iss", %{conn: conn} do
      conn =
        get(conn, ~p"/oauth/authorize", authorize_params(%{"code_challenge_method" => "plain"}))

      assert %{"error" => "invalid_request", "state" => "xyz", "iss" => "http://localhost:4000"} =
               redirect_query(conn)
    end

    test "sends a signed-out browser to the sign-in page, to come back after", %{conn: conn} do
      conn = get(conn, ~p"/oauth/authorize", authorize_params())
      assert redirected_to(conn) == ~p"/users/log-in"
      assert get_session(conn, :user_return_to) =~ "/oauth/authorize?"
    end

    test "prompt=none never shows the sign-in page", %{conn: conn} do
      conn = get(conn, ~p"/oauth/authorize", authorize_params(%{"prompt" => "none"}))
      assert %{"error" => "login_required", "state" => "xyz"} = redirect_query(conn)
    end

    test "prompt=login asks for the password again", %{conn: conn} do
      conn =
        conn
        |> log_in_user(user_fixture())
        |> get(~p"/oauth/authorize", authorize_params(%{"prompt" => "login"}))

      assert redirected_to(conn) == ~p"/users/log-in"
      refute get_session(conn, :user_return_to) =~ "prompt"
    end

    test "refuses a disabled account", %{conn: conn} do
      user = user_fixture() |> Ecto.Changeset.change(disabled: true) |> Repo.update!()
      conn = conn |> log_in_user(user) |> get(~p"/oauth/authorize", authorize_params())
      assert %{"error" => "access_denied"} = redirect_query(conn)
    end

    test "a loopback redirect may use any port, and the code is bound to it" do
      {:ok, client} =
        Thalia.Apps.create_client(Thalia.Accounts.Scope.for_user(admin_fixture()), %{
          "name" => "CLI",
          "redirect_uris" => ["http://127.0.0.1/callback"],
          "grant_types" => ["authorization_code"],
          "scopes" => ["openid"]
        })

      used = "http://127.0.0.1:51234/callback"

      conn =
        build_conn()
        |> log_in_user(user_fixture())
        # A registered app asks first: answer the consent page with Allow.
        |> post(
          ~p"/oauth/authorize",
          authorize_params(%{
            "decision" => "allow",
            "client_id" => client.client_id,
            "redirect_uri" => used,
            "scope" => "openid"
          })
        )

      assert String.starts_with?(redirected_to(conn), used <> "?")
      %{"code" => code} = URI.decode_query(URI.parse(redirected_to(conn)).query)

      token = fn redirect_uri ->
        post(build_conn(), ~p"/oauth/token", %{
          "grant_type" => "authorization_code",
          "client_id" => client.client_id,
          "code" => code,
          "redirect_uri" => redirect_uri,
          "code_verifier" => @verifier
        })
      end

      # The token request must repeat the port actually used, not another.
      assert %{"error" => "invalid_grant"} =
               token.("http://127.0.0.1:9999/callback") |> json_response(400)
    end

    test "a loopback redirect's code exchanges with the same port" do
      {:ok, client} =
        Thalia.Apps.create_client(Thalia.Accounts.Scope.for_user(admin_fixture()), %{
          "name" => "CLI",
          "redirect_uris" => ["http://localhost/callback"],
          "grant_types" => ["authorization_code"],
          "scopes" => ["openid"]
        })

      used = "http://localhost:40001/callback"

      conn =
        build_conn()
        |> log_in_user(user_fixture())
        # A registered app asks first: answer the consent page with Allow.
        |> post(
          ~p"/oauth/authorize",
          authorize_params(%{
            "decision" => "allow",
            "client_id" => client.client_id,
            "redirect_uri" => used,
            "scope" => "openid"
          })
        )

      %{"code" => code} = URI.decode_query(URI.parse(redirected_to(conn)).query)

      conn =
        post(build_conn(), ~p"/oauth/token", %{
          "grant_type" => "authorization_code",
          "client_id" => client.client_id,
          "code" => code,
          "redirect_uri" => used,
          "code_verifier" => @verifier
        })

      assert %{"access_token" => _} = json_response(conn, 200)
    end

    test "accepts the old readable client id, for released app builds" do
      assert code_for(user_fixture(), %{"client_id" => "calliope-ios"})
    end
  end

  describe "consent" do
    setup do
      {:ok, client} =
        Thalia.Apps.create_client(Thalia.Accounts.Scope.for_user(admin_fixture()), %{
          "name" => "Some app",
          "redirect_uris" => ["https://app.example/cb"],
          "grant_types" => ["authorization_code"],
          "scopes" => ["openid", "profile", "library:read", "admin"]
        })

      params =
        authorize_params(%{
          "client_id" => client.client_id,
          "redirect_uri" => "https://app.example/cb",
          "scope" => "openid library:read admin"
        })

      %{client: client, params: params, user: user_fixture()}
    end

    defp app_query(conn) do
      location = redirected_to(conn)
      assert String.starts_with?(location, "https://app.example/cb?")
      URI.decode_query(URI.parse(location).query)
    end

    test "a registered app asks first, listing only what the role allows", ctx do
      conn = build_conn() |> log_in_user(ctx.user) |> get(~p"/oauth/authorize", ctx.params)
      html = html_response(conn, 200)
      doc = LazyHTML.from_document(html)

      refute Enum.empty?(LazyHTML.query(doc, "#oauth-consent"))
      grants = doc |> LazyHTML.query("#oauth-consent-grants li") |> LazyHTML.text()
      assert grants =~ "Browse your libraries"
      refute grants =~ "Administer", "a user's role doesn't allow admin"
    end

    test "Allow gives a code", ctx do
      conn =
        build_conn()
        |> log_in_user(ctx.user)
        |> post(~p"/oauth/authorize", Map.put(ctx.params, "decision", "allow"))

      assert %{"code" => _, "state" => "xyz"} = app_query(conn)
    end

    test "Deny goes back with access_denied", ctx do
      conn =
        build_conn()
        |> log_in_user(ctx.user)
        |> post(~p"/oauth/authorize", Map.put(ctx.params, "decision", "deny"))

      assert %{"error" => "access_denied", "state" => "xyz"} = app_query(conn)
    end

    test "the answer is checked like the request: a changed redirect is refused", ctx do
      params = %{ctx.params | "redirect_uri" => "https://evil.example/cb"}

      conn =
        build_conn()
        |> log_in_user(ctx.user)
        |> post(~p"/oauth/authorize", Map.put(params, "decision", "allow"))

      assert html_response(conn, 400)
    end

    test "prompt=none can't ask, so it answers consent_required", ctx do
      conn =
        build_conn()
        |> log_in_user(ctx.user)
        |> get(~p"/oauth/authorize", Map.put(ctx.params, "prompt", "none"))

      assert %{"error" => "consent_required"} = app_query(conn)
    end

    test "built-in apps don't ask, unless prompt=consent", ctx do
      conn =
        build_conn() |> log_in_user(ctx.user) |> get(~p"/oauth/authorize", authorize_params())

      assert %{"code" => _} = redirect_query(conn)

      conn =
        build_conn()
        |> log_in_user(ctx.user)
        |> get(~p"/oauth/authorize", authorize_params(%{"prompt" => "consent"}))

      assert html_response(conn, 200) =~ "oauth-consent"
    end

    test "signed out, it asks for the password before asking", ctx do
      conn = get(build_conn(), ~p"/oauth/authorize", ctx.params)
      assert redirected_to(conn) == ~p"/users/log-in"
    end
  end

  describe "authorization_code grant" do
    test "gives tokens matching the spec" do
      user = user_fixture()
      json = sign_in(user)

      assert_schema(json, "TokenResponse")
      assert json["scope"] == "openid profile library:read playback"

      %JOSE.JWT{fields: claims} = JOSE.JWT.peek_payload(json["id_token"])
      assert claims["aud"] == @ios
      assert claims["nonce"] == "n-0S6"
      assert claims["preferred_username"] == user.username
    end

    test "a user doesn't get admin scopes even when the client may ask" do
      Repo.update_all(from(c in Thalia.Apps.Client, where: c.client_id == ^@ios),
        set: [scopes: Thalia.Apps.scopes()]
      )

      json = sign_in(user_fixture(), %{"scope" => "openid admin"})
      assert json["scope"] == "openid"
    end

    test "a wrong verifier is refused, and burns the code" do
      code = code_for(user_fixture())

      assert %{"error" => "invalid_grant"} =
               code |> exchange("x" <> @verifier) |> json_response(400)

      assert %{"error" => "invalid_grant"} = code |> exchange() |> json_response(400)
    end

    test "a replayed code revokes the refresh token it gave" do
      code = code_for(user_fixture())
      %{"refresh_token" => rt} = code |> exchange() |> json_response(200)

      assert %{"error" => "invalid_grant"} = code |> exchange() |> json_response(400)
      assert %{"error" => "invalid_grant"} = rt |> refresh() |> json_response(400)

      assert [%{type: "code_replayed", ip: "127.0.0.1"}] =
               Repo.all(from e in Thalia.Security.AuditEvent, where: e.type == "code_replayed")
    end

    test "answers with no-store", %{conn: conn} do
      conn = post(conn, ~p"/oauth/token", %{"grant_type" => "refresh_token", "client_id" => @ios})
      assert get_resp_header(conn, "cache-control") == ["no-store"]
    end

    test "an unknown client is a 401", %{conn: conn} do
      conn = post(conn, ~p"/oauth/token", %{"grant_type" => "refresh_token", "client_id" => "x"})
      assert %{"error" => "invalid_client"} = json_response(conn, 401)
    end

    test "remembers the device's user agent with the refresh token" do
      code = code_for(user_fixture())

      build_conn()
      |> put_req_header("user-agent", "calliope/1.0 iOS")
      |> post(~p"/oauth/token", %{
        "grant_type" => "authorization_code",
        "client_id" => @ios,
        "code" => code,
        "redirect_uri" => @redirect,
        "code_verifier" => @verifier
      })

      assert Repo.one(from t in RefreshToken, select: t.user_agent) == "calliope/1.0 iOS"
    end
  end

  describe "refresh_token grant" do
    test "rotates, and reusing an old token signs the device out" do
      %{"refresh_token" => first} = sign_in(user_fixture())

      %{"refresh_token" => second} = json = first |> refresh() |> json_response(200)
      assert_schema(json, "TokenResponse")
      assert second != first

      # The old one came back, so it must have been copied: both stop working.
      assert %{"error" => "invalid_grant"} = first |> refresh() |> json_response(400)
      assert %{"error" => "invalid_grant"} = second |> refresh() |> json_response(400)

      assert [%{type: "refresh_token_reused", ip: "127.0.0.1"} | _] =
               Repo.all(
                 from e in Thalia.Security.AuditEvent, where: e.type == "refresh_token_reused"
               )
    end

    test "stops once the account is disabled" do
      user = user_fixture()
      %{"refresh_token" => rt} = sign_in(user)
      Repo.update!(Ecto.Changeset.change(user, disabled: true))
      assert %{"error" => "invalid_grant"} = rt |> refresh() |> json_response(400)
    end

    test "may narrow the scopes, never widen them" do
      %{"refresh_token" => rt} = sign_in(user_fixture())

      conn =
        post(build_conn(), ~p"/oauth/token", %{
          "grant_type" => "refresh_token",
          "client_id" => @ios,
          "refresh_token" => rt,
          "scope" => "openid admin"
        })

      assert %{"error" => "invalid_scope"} = json_response(conn, 400)
    end
  end

  describe "POST /oauth/revoke" do
    test "signs the device out, and is fine with unknown tokens" do
      %{"refresh_token" => rt} = sign_in(user_fixture())

      revoke = fn token ->
        post(build_conn(), ~p"/oauth/revoke", %{
          "token" => token,
          "token_type_hint" => "refresh_token",
          "client_id" => @ios
        })
      end

      assert revoke.(rt).status == 200
      assert revoke.("unknown").status == 200
      assert %{"error" => "invalid_grant"} = rt |> refresh() |> json_response(400)
    end
  end

  describe "device flow" do
    defp start_device do
      build_conn()
      |> post(~p"/oauth/device_authorization", %{
        "client_id" => @tv,
        "scope" => "openid profile library:read playback"
      })
      |> json_response(200)
    end

    defp poll(device_code) do
      post(build_conn(), ~p"/oauth/token", %{
        "grant_type" => @device_grant,
        "client_id" => @tv,
        "device_code" => device_code
      })
    end

    # Pretends the device waited its interval since the last poll.
    defp wait_interval do
      Repo.update_all(DeviceCode, set: [last_polled_at: ~U[2000-01-01 00:00:00Z]])
    end

    test "pending, slow_down, approved, then tokens exactly once" do
      device = start_device()
      assert_schema(device, "DeviceAuthorization")
      assert device["user_code"] =~ ~r/\A[B-Z]{4}-[B-Z]{4}\z/
      assert device["verification_uri"] == "http://localhost:4000/oauth/device"

      assert %{"error" => "authorization_pending"} =
               poll(device["device_code"]) |> json_response(400)

      assert %{"error" => "slow_down"} = poll(device["device_code"]) |> json_response(400)
      assert Repo.one(from d in DeviceCode, select: d.interval) == 10

      scope = Thalia.Accounts.Scope.for_user(user_fixture())
      assert {:ok, %{grants: grants}} = Thalia.DeviceAuth.lookup(scope, device["user_code"])
      assert "Play" in grants
      assert :ok = Thalia.DeviceAuth.decide(scope, String.downcase(device["user_code"]), true)

      wait_interval()
      json = poll(device["device_code"]) |> json_response(200)
      assert_schema(json, "TokenResponse")
      assert json["refresh_token"]

      wait_interval()
      assert %{"error" => "invalid_grant"} = poll(device["device_code"]) |> json_response(400)
    end

    test "a device asking at one of the server's addresses is sent to that one, and its tokens work at any" do
      server = Application.get_env(:thalia, :server, [])
      on_exit(fn -> Application.put_env(:thalia, :server, server) end)
      {:ok, _} = Thalia.Server.Settings.save("server.endpoints", "https://media.example.com")

      device =
        %{build_conn() | host: "media.example.com"}
        |> post(~p"/oauth/device_authorization", %{"client_id" => @tv, "scope" => "library:read"})
        |> json_response(200)

      assert device["verification_uri"] == "https://media.example.com/oauth/device"
      assert start_device()["verification_uri"] == "http://localhost:4000/oauth/device"

      scope = Thalia.Accounts.Scope.for_user(user_fixture())
      assert :ok = Thalia.DeviceAuth.decide(scope, device["user_code"], true)
      %{"access_token" => token} = poll(device["device_code"]) |> json_response(200)

      for host <- ["media.example.com", "100.101.102.103"] do
        %{build_conn() | host: host}
        |> put_req_header("authorization", "Bearer " <> token)
        |> get(~p"/api/v1/libraries")
        |> json_response(200)
      end
    end

    test "denied" do
      device = start_device()
      scope = Thalia.Accounts.Scope.for_user(user_fixture())
      assert :ok = Thalia.DeviceAuth.decide(scope, device["user_code"], false)
      assert %{"error" => "access_denied"} = poll(device["device_code"]) |> json_response(400)
      assert {:error, :not_found} = Thalia.DeviceAuth.lookup(scope, device["user_code"])
    end

    test "expired" do
      device = start_device()
      Repo.update_all(DeviceCode, set: [expires_at: ~U[2000-01-01 00:00:00Z]])
      assert %{"error" => "expired_token"} = poll(device["device_code"]) |> json_response(400)
    end

    test "the iOS client may not use it" do
      conn = post(build_conn(), ~p"/oauth/device_authorization", %{"client_id" => @ios})
      assert %{"error" => "unauthorized_client"} = json_response(conn, 400)
    end

    test "/oauth/device goes on to /connect with the code", %{conn: conn} do
      conn = get(conn, ~p"/oauth/device?user_code=BCDF-GHJK")
      assert redirected_to(conn) == "/connect?user_code=BCDF-GHJK"
    end

    test "/link is the same, with the code in the path or the query" do
      for path <- ["/link/BCDF-GHJK", "/link?user_code=BCDF-GHJK"] do
        assert redirected_to(get(build_conn(), path)) == "/connect?user_code=BCDF-GHJK"
      end

      assert redirected_to(get(build_conn(), ~p"/link")) == "/connect"
      assert redirected_to(get(build_conn(), "/link?user_code=")) == "/connect"
    end

    test "a scanned /link code survives signing in and fills in /connect" do
      conn = get(build_conn(), ~p"/link/BCDF-GHJK")
      conn = get(recycle(conn), redirected_to(conn))
      assert redirected_to(conn) == ~p"/users/log-in"
      assert get_session(conn, :user_return_to) == "/connect?user_code=BCDF-GHJK"

      html =
        build_conn()
        |> log_in_user(user_fixture())
        |> get("/connect?user_code=BCDF-GHJK")
        |> html_response(200)

      assert html =~ ~s(value="BCDF-GHJK")
    end
  end

  describe "bearer tokens" do
    test "work on /api/v1" do
      %{"access_token" => token} = sign_in(user_fixture())
      conn = token |> with_token() |> get(~p"/api/v1/libraries/1/items")
      # Signed in; the library doesn't exist because Thalia.Media is a stub.
      assert json_response(conn, 404)
    end

    test "a bad one is a 401 that says so" do
      conn = "nonsense" |> with_token() |> get(~p"/api/v1/libraries/1/items")
      assert json_response(conn, 401)
      assert [header] = get_resp_header(conn, "www-authenticate")
      assert header =~ ~s(error="invalid_token")
    end

    test "an id_token isn't an access token" do
      %{"id_token" => id_token} = sign_in(user_fixture())
      conn = id_token |> with_token() |> get(~p"/api/v1/libraries/1/items")
      assert json_response(conn, 401)
    end

    test "a token without library:read can't list items" do
      %{"access_token" => token} = sign_in(user_fixture(), %{"scope" => "openid"})
      conn = token |> with_token() |> get(~p"/api/v1/libraries/1/items")
      assert json_response(conn, 403)
    end

    test "userinfo says who it is for" do
      user = user_fixture()
      %{"access_token" => token} = sign_in(user)
      json = token |> with_token() |> get(~p"/oauth/userinfo") |> json_response(200)

      assert_schema(json, "UserInfo")

      assert json == %{
               "sub" => to_string(user.id),
               "preferred_username" => user.username,
               "role" => "user"
             }
    end

    test "userinfo needs a token, not the cookie", %{conn: conn} do
      conn = conn |> log_in_user(user_fixture()) |> get(~p"/oauth/userinfo")
      assert %{"error" => "invalid_token"} = json_response(conn, 401)
    end
  end
end

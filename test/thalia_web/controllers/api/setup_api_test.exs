defmodule ThaliaWeb.API.SetupAPITest do
  @moduledoc """
  First-run setup over the API, as the iOS app does it on a fresh server: the setup token
  from the log exchanged for the first admin (and the app's client), once.
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI

  @token "test-setup-token"

  # The setup token lives in one process for the whole server: give it a known one, and put
  # back what it had after.
  setup do
    original = :sys.get_state(Thalia.Setup)
    :sys.replace_state(Thalia.Setup, &%{&1 | token: @token, claimed: false, failures: []})
    on_exit(fn -> :sys.replace_state(Thalia.Setup, fn _ -> original end) end)
  end

  defp post_setup(conn, body),
    do:
      conn
      |> put_req_header("content-type", "application/json")
      |> post("/api/v1/setup", Jason.encode!(body))

  test "the setup token makes the first admin, once", %{conn: conn} do
    assert %{"open" => true} = conn |> get("/api/v1/setup") |> json_response(200)

    admin = %{token: @token, username: "zoe", password: "a long password"}
    conn |> post_setup(%{admin | token: "guess"}) |> json_response(403)
    # An unusable password leaves the token working.
    conn |> post_setup(%{admin | password: "short"}) |> json_response(400)

    client = %{clientId: "tv.kodi", redirectUris: ["tv.kodi://callback"]}
    created = conn |> post_setup(Map.put(admin, :client, client)) |> json_response(201)
    assert_schema(Map.drop(created, ["client", "clientSecret"]), "User")
    assert %{"username" => "zoe", "role" => "admin", "clientSecret" => nil} = created
    assert_schema(created["client"], "OAuthClient")

    assert %{"open" => false} = conn |> get("/api/v1/setup") |> json_response(200)
    conn |> post_setup(%{admin | username: "mal"}) |> json_response(409)
  end

  test "too many wrong tokens close setup for a while", %{conn: conn} do
    for _ <- 1..10, do: conn |> post_setup(%{token: "guess"}) |> json_response(403)

    body = %{token: @token, username: "zoe", password: "a long password"}
    conn |> post_setup(body) |> json_response(429)
  end
end

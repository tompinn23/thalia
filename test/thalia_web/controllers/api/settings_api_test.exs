defmodule ThaliaWeb.API.SettingsAPITest do
  @moduledoc """
  Server settings over the API, as the iOS app's admin screens use them: listed, changed,
  reset, refused when out of range or locked, and put over the config at startup. Every JSON
  response is checked against priv/openapi.yaml.
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures

  # Settings change the application's config, which every test shares: put it back after.
  setup %{conn: conn} do
    keys = [:server, :discovery, :trickplay, :locked_settings]
    config = Map.new(keys, &{&1, Application.fetch_env(:thalia, &1)})
    defaults = :persistent_term.get({Thalia.Server.Settings, :defaults}, nil)

    on_exit(fn ->
      for {key, value} <- config do
        case value do
          {:ok, value} -> Application.put_env(:thalia, key, value)
          :error -> Application.delete_env(:thalia, key)
        end
      end

      if defaults, do: :persistent_term.put({Thalia.Server.Settings, :defaults}, defaults)
    end)

    %{conn: log_in_user(conn, admin_fixture())}
  end

  defp put_setting(conn, key, value) do
    conn
    |> put_req_header("x-csrf", "1")
    |> put_req_header("content-type", "application/json")
    |> put("/api/v1/settings/#{key}", Jason.encode!(%{value: value}))
  end

  defp setting(conn, key),
    do: conn |> get("/api/v1/settings") |> json_response(200) |> Enum.find(&(&1["key"] == key))

  test "a setting read as it's used changes at once, and resets", %{conn: conn} do
    listed = conn |> get("/api/v1/settings") |> json_response(200)
    Enum.each(listed, &assert_schema(&1, "SettingEntry"))
    assert %{"value" => nil, "source" => "default"} = setting(conn, "server.name")

    named = conn |> put_setting("server.name", "Den") |> json_response(200)
    assert %{"value" => "Den", "source" => "file", "pendingRestart" => false} = named
    assert %{"name" => "Den"} = conn |> get("/api/v1/system/info") |> json_response(200)

    reset = conn |> put_setting("server.name", nil) |> json_response(200)
    assert %{"value" => nil, "source" => "default"} = reset
    assert %{"name" => "calliope"} = conn |> get("/api/v1/system/info") |> json_response(200)
  end

  test "values are checked", %{conn: conn} do
    conn |> put_setting("trickplay.width", "9999") |> json_response(400)
    conn |> put_setting("trickplay.width", "wide") |> json_response(400)
    conn |> put_setting("trickplay.enabled", "yes") |> json_response(400)
    conn |> put_setting("cors.origins", "x") |> json_response(404)

    Application.put_env(:thalia, :locked_settings, ["discovery.enabled"])
    conn |> put_setting("discovery.enabled", "true") |> json_response(409)
    assert %{"source" => "locked"} = setting(conn, "discovery.enabled")
  end

  test "one read at startup waits for a restart, which puts it over the config",
       %{conn: conn} do
    saved = conn |> put_setting("trickplay.max-concurrent", "3") |> json_response(200)
    assert %{"value" => "3", "pendingRestart" => true} = saved
    refute Keyword.get(Application.get_env(:thalia, :trickplay), :workers) == 3

    # What the application's start does.
    :ignore = Thalia.Server.Settings.apply_saved()
    assert Keyword.get(Application.get_env(:thalia, :trickplay), :workers) == 3
    assert %{"pendingRestart" => false} = setting(conn, "trickplay.max-concurrent")
  end

  test "the machine's addresses are suggested with the server's port", %{conn: conn} do
    addresses = conn |> get("/api/v1/system/addresses") |> json_response(200)
    Enum.each(addresses, &assert_schema(&1, "DetectedAddress"))
    port = ThaliaWeb.Endpoint.config(:http)[:port]

    for %{"url" => url} <- addresses do
      case URI.parse(url) do
        %URI{scheme: "http", port: ^port, host: host} ->
          refute String.starts_with?(host, ["127.", "169.254."])

        # A reverse DNS name, for a TLS proxy in front.
        %URI{scheme: "https", port: 443, host: host} ->
          assert host =~ "."
      end
    end
  end

  test "apps are told every address, until an admin lists them", %{conn: conn} do
    info = conn |> get("/api/v1/system/info") |> json_response(200)
    assert [issuer | detected] = info["endpoints"]
    assert issuer == Thalia.OAuth.issuer()
    assert Enum.all?(detected, &String.starts_with?(&1, "http://"))

    listed = "https://media.example.com/, http://100.101.102.103:4000,https://media.example.com"
    saved = conn |> put_setting("server.endpoints", listed) |> json_response(200)
    assert %{"value" => "https://media.example.com,http://100.101.102.103:4000"} = saved

    assert %{"endpoints" => ["https://media.example.com", "http://100.101.102.103:4000"]} =
             conn |> get("/api/v1/system/info") |> json_response(200)

    conn |> put_setting("server.endpoints", "media.example.com") |> json_response(400)

    conn
    |> put_setting("server.endpoints", "https://media.example.com/thalia")
    |> json_response(400)

    conn |> put_setting("server.endpoints", "ftp://media.example.com") |> json_response(400)

    conn |> put_setting("server.endpoints", nil) |> json_response(200)

    assert %{"endpoints" => [^issuer | _]} =
             conn |> get("/api/v1/system/info") |> json_response(200)
  end

  test "settings and addresses are for admins only" do
    conn = log_in_user(build_conn(), user_fixture())
    conn |> get("/api/v1/settings") |> json_response(403)
    conn |> get("/api/v1/system/addresses") |> json_response(403)
  end
end

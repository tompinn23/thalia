defmodule ThaliaWeb.API.AccountAPITest do
  @moduledoc """
  Accounts, apps and the signed-in account's own settings over the API, as the iOS app's admin
  and account screens use them. Every JSON response is checked against priv/openapi.yaml.
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures

  defp write(conn),
    do:
      conn |> put_req_header("x-csrf", "1") |> put_req_header("content-type", "application/json")

  setup %{conn: conn} do
    admin = admin_fixture()
    %{conn: log_in_user(conn, admin), admin: admin}
  end

  test "an admin manages accounts", %{conn: conn, admin: admin} do
    body = Jason.encode!(%{username: "river", password: "a long password", role: "user"})
    created = conn |> write() |> post("/api/v1/users", body) |> json_response(201)
    assert_schema(created, "User")
    assert %{"username" => "river", "role" => "user", "disabled" => false} = created

    taken = conn |> write() |> post("/api/v1/users", body) |> json_response(409)
    assert taken["title"] == "That username is taken"

    listed = conn |> get("/api/v1/users") |> json_response(200)
    Enum.each(listed, &assert_schema(&1, "User"))
    assert "river" in Enum.map(listed, & &1["username"])

    disabled =
      conn
      |> write()
      |> patch("/api/v1/users/#{created["id"]}", Jason.encode!(%{disabled: true}))
      |> json_response(200)

    assert disabled["disabled"]

    # The only admin can't stop being one.
    conn
    |> write()
    |> patch("/api/v1/users/#{admin.id}", Jason.encode!(%{role: "user"}))
    |> json_response(409)

    assert conn |> get("/api/v1/users/#{created["id"]}/devices") |> json_response(200) == []
    conn |> get("/api/v1/users/999999/devices") |> json_response(404)

    assert conn |> write() |> post("/api/v1/users/#{created["id"]}/sign-out") |> response(204)
    assert conn |> write() |> delete("/api/v1/users/#{created["id"]}") |> response(204)
  end

  test "an admin manages apps", %{conn: conn} do
    body = Jason.encode!(%{clientId: "kodi", redirectUris: ["tv.kodi://callback"]})
    created = conn |> write() |> post("/api/v1/clients", body) |> json_response(201)
    assert_schema(created, "CreatedClient")
    assert %{"client" => %{"name" => "kodi", "type" => "public"}, "clientSecret" => nil} = created

    confidential = Jason.encode!(%{clientId: "box", type: "confidential"})
    conn |> write() |> post("/api/v1/clients", confidential) |> json_response(400)

    listed = conn |> get("/api/v1/clients") |> json_response(200)
    Enum.each(listed, &assert_schema(&1, "OAuthClient"))
    built_in = Enum.find(listed, & &1["builtIn"])

    conn |> write() |> delete("/api/v1/clients/#{built_in["clientId"]}") |> json_response(403)

    client_id = created["client"]["clientId"]
    assert conn |> write() |> delete("/api/v1/clients/#{client_id}") |> response(204)
  end

  test "changing your password needs the current one, and signs you out", %{conn: conn} do
    assert conn |> get("/api/v1/me/devices") |> json_response(200) == []

    wrong = Jason.encode!(%{currentPassword: "not it at all", newPassword: "another password"})
    conn |> write() |> post("/api/v1/me/password", wrong) |> json_response(403)

    right =
      Jason.encode!(%{currentPassword: valid_user_password(), newPassword: "another password"})

    assert conn |> write() |> post("/api/v1/me/password", right) |> response(204)
    # The browser session went with the old password.
    conn |> get("/api/v1/me") |> json_response(401)
  end

  test "accounts and apps are for admins only" do
    conn = log_in_user(build_conn(), user_fixture())
    conn |> get("/api/v1/users") |> json_response(403)
    conn |> get("/api/v1/clients") |> json_response(403)
  end
end

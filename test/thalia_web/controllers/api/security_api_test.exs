defmodule ThaliaWeb.API.SecurityAPITest do
  @moduledoc """
  The audit log and signing keys over the API, as the iOS app's admin screens use them:
  events recorded where things happen, with who did them and from where. Every JSON
  response is checked against priv/openapi.yaml.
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

  defp events(conn) do
    page = conn |> get("/api/v1/audit") |> json_response(200)
    assert_schema(page, "AuditPage")
    page["items"]
  end

  test "what admins and sign-ins do is in the audit log", %{conn: conn, admin: admin} do
    body = Jason.encode!(%{username: "wash", password: "a long password"})
    %{"id" => wash} = conn |> write() |> post("/api/v1/users", body) |> json_response(201)
    conn |> write() |> patch("/api/v1/users/#{wash}", Jason.encode!(%{role: "admin"}))

    # A wrong password, in the browser.
    post(build_conn(), ~p"/users/log-in", %{
      "user" => %{"username" => "wash", "password" => "nope"}
    })

    [failed, promoted, created | _] = events(conn)

    assert %{
             "type" => "sign_in_failed",
             "username" => "wash",
             "userId" => nil,
             "ip" => "127.0.0.1"
           } =
             failed

    assert %{"type" => "role_changed", "userId" => ^wash, "detail" => "user → admin"} = promoted
    admin_id = admin.id

    assert %{
             "type" => "user_created",
             "userId" => ^wash,
             "actorId" => ^admin_id,
             "ip" => "127.0.0.1"
           } =
             created
  end

  test "keys are listed and rotated", %{conn: conn} do
    # Signing a token makes the first key.
    _ = Thalia.OAuth.Keys.signing_key()

    %{"kid" => kid} =
      conn |> write() |> post("/api/v1/keys/rotate", Jason.encode!(%{})) |> json_response(200)

    keys = conn |> get("/api/v1/keys") |> json_response(200)
    Enum.each(keys, &assert_schema(&1, "KeyInfo"))

    assert [%{"kid" => ^kid, "use" => "access-token", "retiredAt" => nil}, %{"retiredAt" => _}] =
             keys

    assert [%{"type" => "keys_rotated", "detail" => ^kid} | _] = events(conn)

    conn
    |> write()
    |> post("/api/v1/keys/rotate", Jason.encode!(%{immediate: "yes"}))
    |> json_response(400)
  end

  test "the audit log and keys are for admins only" do
    conn = log_in_user(build_conn(), user_fixture())
    conn |> get("/api/v1/audit") |> json_response(403)
    conn |> get("/api/v1/keys") |> json_response(403)
  end
end

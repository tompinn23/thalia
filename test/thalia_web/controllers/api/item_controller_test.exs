defmodule ThaliaWeb.API.ItemControllerTest do
  @moduledoc """
  The endpoint end to end, against the stub backend. Every response, errors
  included, is checked against priv/openapi.yaml. Once `Thalia.Media` is
  implemented, add a test that lists real items and checks "ItemPage".
  """
  use ThaliaWeb.ConnCase, async: true

  import ThaliaWeb.OpenAPI

  defp get_items(conn, query \\ ""), do: get(conn, "/api/v1/libraries/1/items" <> query)

  test "without a signed-in user: 401 with WWW-Authenticate", %{conn: conn} do
    conn = get_items(conn)
    assert_schema(json_response(conn, 401), "Error")
    assert [~s(Bearer realm="calliope")] = get_resp_header(conn, "www-authenticate")
  end

  describe "signed in" do
    setup :register_and_log_in_user

    test "a library that doesn't exist: 404", %{conn: conn} do
      body = conn |> get_items() |> json_response(404)
      assert_schema(body, "Error")
      assert body["status"] == 404
    end

    test "bad paging: 400 with per-field details", %{conn: conn} do
      body = conn |> get_items("?limit=0&sort=sideways") |> json_response(400)
      assert_schema(body, "Error")
      assert body["details"]["limit"] == ["must be greater than or equal to 1"]
      assert body["details"]["sort"] == ["is invalid"]
    end
  end
end

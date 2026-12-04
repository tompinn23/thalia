defmodule ThaliaWeb.API.SystemControllerTest do
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI

  test "anyone can ask who the server is, and it's the same server each time", %{conn: conn} do
    info = conn |> get("/api/v1/system/info") |> json_response(200)
    assert_schema(info, "SystemInfo")
    assert info["url"] == Thalia.OAuth.issuer()
    assert hd(info["endpoints"]) == info["url"]

    assert %{"id" => id} = build_conn() |> get("/api/v1/system/info") |> json_response(200)
    assert id == info["id"] and id != ""
  end
end

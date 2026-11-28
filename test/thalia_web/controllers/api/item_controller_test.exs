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

    test "lists a library's shows, sorted and paged", %{conn: conn} do
      alias Thalia.Media.{Item, Library}
      alias Thalia.Repo

      library = Repo.insert!(%Library{name: "TV", type: :shows, scan_interval_minutes: 60})

      show = fn title, year ->
        Repo.insert!(%Item{
          library_id: library.id,
          key: "show:#{title}:#{year}",
          type: :show,
          title: title,
          sort_title: Thalia.Scanner.SortTitles.of(title),
          year: year,
          content_updated_at: DateTime.utc_now(:second)
        })
      end

      firefly = show.("Firefly", 2002)
      office = show.("The Office", 2005)
      lost = show.("Lost", 2004)

      Repo.insert!(%Item{
        library_id: library.id,
        parent_id: firefly.id,
        key: "show:Firefly:2002/season:1",
        type: :season,
        title: "Season 1",
        sort_title: "00001",
        season_number: 1
      })

      list = fn query ->
        body = conn |> get("/api/v1/libraries/#{library.id}/items" <> query) |> json_response(200)
        assert_schema(body, "ItemPage")
        {Enum.map(body["items"], & &1["id"]), body["total"]}
      end

      assert list.("") == {[firefly.id, lost.id, office.id], 3}
      assert list.("?sort=year-desc&limit=2&offset=1") == {[lost.id, firefly.id], 3}
      assert list.("?year=2004") == {[lost.id], 1}
      assert list.("?watch=watched") == {[], 0}
    end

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

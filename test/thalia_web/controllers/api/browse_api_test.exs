defmodule ThaliaWeb.API.BrowseAPITest do
  @moduledoc """
  The client-facing API end to end, as an app would use it: libraries and their items, an
  item's detail, children, episodes and files, search, watch state, the account and its
  preferences, continue watching and history, playlists and collections, now playing and
  health. Every JSON response is checked against priv/openapi.yaml.
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures
  import Thalia.MediaFixtures

  alias Thalia.Media.Item
  alias Thalia.Repo

  setup %{conn: conn} do
    library =
      library_fixture(:shows, "E:/TV", [
        "Firefly/Season 01/Firefly - S01E01 - Serenity.mkv",
        "Firefly/Season 01/Firefly - S01E02 - The Train Job.mkv",
        "Firefly/Specials/Firefly - S00E01 - Gag Reel.mkv"
      ])

    admin = admin_fixture()
    %{conn: log_in_user(conn, admin), library: library}
  end

  defp item(type, title), do: Repo.get_by!(Item, type: type, title: title)

  defp write(conn),
    do:
      conn |> put_req_header("x-csrf", "1") |> put_req_header("content-type", "application/json")

  defp page(body) do
    assert_schema(body, "ItemPage")
    Enum.map(body["items"], & &1["title"])
  end

  test "browsing a library down to an episode's files", %{conn: conn, library: library} do
    [listed] = conn |> get("/api/v1/libraries") |> json_response(200)
    assert_schema(listed, "Library")

    assert %{"name" => "shows E:/TV", "type" => "shows", "roots" => [%{"path" => "E:/TV"}]} =
             listed

    assert_schema(conn |> get("/api/v1/libraries/#{library.id}") |> json_response(200), "Library")

    assert %{"genres" => [], "years" => []} =
             conn |> get("/api/v1/libraries/#{library.id}/filters") |> json_response(200)

    assert page(conn |> get("/api/v1/libraries/#{library.id}/recent") |> json_response(200)) == [
             "Firefly"
           ]

    assert page(conn |> get("/api/v1/search/fire") |> json_response(200)) == ["Firefly"]

    show = item(:show, "Firefly")
    detail = conn |> get("/api/v1/items/#{show.id}") |> json_response(200)
    assert_schema(detail, "ItemDetail")
    assert %{"ancestors" => [], "nextUp" => %{"title" => "Serenity"}} = detail

    # Seasons in number order, specials first; every episode flat, likewise.
    assert page(conn |> get("/api/v1/items/#{show.id}/children") |> json_response(200)) == [
             "Specials",
             "Season 1"
           ]

    assert page(conn |> get("/api/v1/items/#{show.id}/episodes?limit=2") |> json_response(200)) ==
             ["Gag Reel", "Serenity"]

    episode = item(:episode, "Serenity")
    detail = conn |> get("/api/v1/items/#{episode.id}") |> json_response(200)
    assert_schema(detail, "ItemDetail")

    assert %{
             "ancestors" => [%{"type" => "show"}, %{"type" => "season", "seasonNumber" => 1}],
             "nextUp" => nil
           } = detail

    [file] = conn |> get("/api/v1/items/#{episode.id}/files") |> json_response(200)
    assert_schema(file, "MediaFile")

    assert_schema(
      conn |> get("/api/v1/items/#{episode.id}/episodes") |> json_response(400),
      "Error"
    )

    assert_schema(conn |> get("/api/v1/items/999999") |> json_response(404), "Error")

    assert_schema(
      conn |> get("/api/v1/libraries/1/recent?limit=0") |> json_response(400),
      "Error"
    )
  end

  test "an item's ratings, cast and crew, and their headshots", %{conn: conn} do
    show = item(:show, "Firefly")
    headshot = "https://image.example/headshots/nathan.jpg"

    Repo.insert!(%Thalia.Metadata.ItemMetadata{
      item_id: show.id,
      content_rating: "TV-14",
      status: :ended,
      ratings: [%Thalia.Metadata.Rating{source: :rotten_tomatoes, value: 76.0, votes: nil}],
      people: [
        %Thalia.Metadata.Person{
          name: "Nathan Fillion",
          kind: :actor,
          role: "Mal",
          image: headshot
        },
        %Thalia.Metadata.Person{name: "Joss Whedon", kind: :director, role: "Director"}
      ],
      fetched_at: DateTime.utc_now(:second)
    })

    # As if it was downloaded before: the file is named after the URL's hash
    hash = :crypto.hash(:sha256, headshot) |> Base.encode16(case: :lower)
    dir = Path.join(Application.fetch_env!(:thalia, :data_dir), "metadata-images")
    File.mkdir_p!(dir)
    File.cp!("test/support/fixtures/images/680x1000.jpg", Path.join(dir, hash <> ".jpg"))
    on_exit(fn -> File.rm(Path.join(dir, hash <> ".jpg")) end)

    detail = conn |> get("/api/v1/items/#{show.id}") |> json_response(200)
    assert_schema(detail, "ItemDetail")

    assert %{
             "contentRating" => "TV-14",
             "status" => "ended",
             "ratings" => [%{"source" => "rottenTomatoes", "value" => 76.0, "votes" => nil}],
             "people" => [
               %{"name" => "Nathan Fillion", "kind" => "actor", "hasImage" => true},
               %{"name" => "Joss Whedon", "kind" => "director", "hasImage" => false}
             ]
           } = detail

    # Lists carry the ratings, not the people
    [listed] = conn |> get("/api/v1/search/fire") |> json_response(200) |> Map.fetch!("items")
    assert %{"ratings" => [_]} = listed
    refute Map.has_key?(listed, "people")

    %{"imageToken" => token} = conn |> get("/api/v1/me") |> json_response(200)
    image = build_conn() |> get("/api/v1/items/#{show.id}/people/0/image?t=#{token}&maxWidth=100")
    assert response_content_type(image, :jpg)
    assert response(image, 200)

    assert conn |> get("/api/v1/items/#{show.id}/people/1/image") |> response(404)
    assert conn |> get("/api/v1/items/#{show.id}/people/-1/image") |> response(400)
  end

  test "watching: progress, played, continue and history", %{conn: conn} do
    serenity = item(:episode, "Serenity")

    body =
      conn
      |> write()
      |> put("/api/v1/items/#{serenity.id}/progress", Jason.encode!(%{positionMs: 600_000}))
      |> json_response(200)

    assert_schema(body, "Item")
    assert %{"watch" => %{"positionMs" => 600_000}} = body

    assert page(conn |> get("/api/v1/me/continue") |> json_response(200)) == ["Serenity"]
    assert page(conn |> get("/api/v1/me/history") |> json_response(200)) == ["Serenity"]

    body = conn |> write() |> put("/api/v1/items/#{serenity.id}/played") |> json_response(200)
    assert %{"watch" => %{"played" => true, "positionMs" => 0}} = body
    # Finished: the show picks up at the next episode.
    show = item(:show, "Firefly")

    assert %{"nextUp" => %{"title" => "The Train Job"}} =
             conn |> get("/api/v1/items/#{show.id}") |> json_response(200)

    assert %{"watch" => %{"played" => false}} =
             conn
             |> write()
             |> delete("/api/v1/items/#{serenity.id}/played")
             |> json_response(200)

    body =
      conn
      |> write()
      |> put("/api/v1/items/#{serenity.id}/progress", Jason.encode!(%{}))
      |> json_response(400)

    assert_schema(body, "Error")
  end

  test "the account, its preferences and its artwork token", %{conn: conn} do
    me = conn |> get("/api/v1/me") |> json_response(200)
    assert_schema(me, "Me")
    assert %{"role" => "admin", "imageToken" => "v1." <> _ = token} = me
    assert "library:read" in me["scopes"]

    # The artwork token opens images (there are none here) without anything else.
    episode = item(:episode, "Serenity")

    assert build_conn()
           |> get("/api/v1/items/#{episode.id}/images/poster?t=#{token}")
           |> response(404)

    assert build_conn() |> get("/api/v1/items/#{episode.id}/images/poster") |> response(401)

    prefs = %{audioLanguages: ["ja", "en"], subtitleLanguages: ["en"], subtitleMode: "foreign"}

    body =
      conn |> write() |> put("/api/v1/me/preferences", Jason.encode!(prefs)) |> json_response(200)

    assert_schema(body, "PlaybackPreferences")
    assert %{"audioLanguages" => ["jpn", "eng"], "subtitleMode" => "foreign"} = body
    assert conn |> get("/api/v1/me/preferences") |> json_response(200) == body

    bad = %{subtitleMode: "sometimes"}

    assert_schema(
      conn |> write() |> put("/api/v1/me/preferences", Jason.encode!(bad)) |> json_response(400),
      "Error"
    )
  end

  test "playlists and collections", %{conn: conn} do
    [serenity, train_job] = [item(:episode, "Serenity"), item(:episode, "The Train Job")]

    playlist =
      conn
      |> write()
      |> post("/api/v1/playlists", Jason.encode!(%{name: "Firefly night"}))
      |> json_response(201)

    assert_schema(playlist, "ItemList")
    id = playlist["id"]

    added =
      conn
      |> write()
      |> post("/api/v1/playlists/#{id}/items", Jason.encode!(%{itemIds: [serenity.id]}))
      |> json_response(200)

    assert_schema(added, "ListAdded")
    assert %{"added" => 1, "list" => %{"itemCount" => 1}} = added

    set =
      conn
      |> write()
      |> put(
        "/api/v1/playlists/#{id}/items",
        Jason.encode!(%{itemIds: [train_job.id, serenity.id]})
      )

    assert_schema(json_response(set, 200), "ItemList")

    assert page(conn |> get("/api/v1/playlists/#{id}/items") |> json_response(200)) == [
             "The Train Job",
             "Serenity"
           ]

    assert conn
           |> write()
           |> delete("/api/v1/playlists/#{id}/items/#{serenity.id}")
           |> response(204)

    assert [%{"itemCount" => 1}] = conn |> get("/api/v1/playlists") |> json_response(200)
    assert conn |> write() |> delete("/api/v1/playlists/#{id}") |> response(204)
    assert_schema(conn |> get("/api/v1/playlists/#{id}") |> json_response(404), "Error")

    bad =
      conn |> write() |> post("/api/v1/playlists/#{id}/items", Jason.encode!(%{itemIds: "all"}))

    assert_schema(json_response(bad, 400), "Error")

    collection =
      conn
      |> write()
      |> post("/api/v1/collections", Jason.encode!(%{name: "Whedon", overview: "Space westerns"}))
      |> json_response(201)

    assert %{"kind" => "collection", "overview" => "Space westerns", "ownerId" => nil} =
             collection

    patched =
      conn
      |> write()
      |> patch("/api/v1/collections/#{collection["id"]}", Jason.encode!(%{name: "Joss"}))
      |> json_response(200)

    assert %{"name" => "Joss"} = patched
  end

  test "now playing is for admins; health is for anyone", %{conn: conn} do
    body = conn |> get("/api/v1/now-playing") |> json_response(200)
    assert_schema(body, "NowPlaying")

    user = conn |> recycle() |> log_in_user(user_fixture())
    assert_schema(user |> get("/api/v1/now-playing") |> json_response(403), "Error")
    # Collections are everybody's to read, admins' to change.
    assert user |> get("/api/v1/collections") |> json_response(200)

    assert_schema(
      user
      |> write()
      |> post("/api/v1/collections", Jason.encode!(%{name: "Mine"}))
      |> json_response(403),
      "Error"
    )

    assert %{"status" => "ok"} = build_conn() |> get("/api/health") |> json_response(200)
  end
end

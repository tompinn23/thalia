defmodule ThaliaWeb.API.DownloadControllerTest do
  @moduledoc """
  Downloads over the API, as the iOS app uses them, checked against priv/openapi.yaml: ask
  for one, see it made, fetch the file (resuming by range, and with a media token alone),
  delete it. Made for real from an audiobook library (quick to encode).
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AudiobookFixtures

  alias Thalia.Downloads.Worker
  alias Thalia.Media.Item
  alias Thalia.Repo
  alias ThaliaWeb.API.DownloadJSON

  setup :register_and_log_in_user

  setup do
    audiobook_library_fixture()
    %{book: Repo.get_by!(Item, title: "The First Book")}
  end

  defp json_post(conn, path, body) do
    conn
    |> put_req_header("content-type", "application/json")
    |> put_req_header("x-csrf", "1")
    |> post(path, Jason.encode!(body))
  end

  test "GET /downloads/profiles", %{conn: conn} do
    body = conn |> get("/api/v1/downloads/profiles") |> json_response(200)
    assert Enum.map(body, & &1["id"]) == ["high", "medium", "low"]
    Enum.each(body, &assert_schema(&1, "DownloadProfile"))
    assert %{"label" => "720p", "bookLabel" => "64 kbps"} = Enum.at(body, 1)
  end

  test "a download asked for, made, fetched by range and deleted", %{conn: conn, book: book} do
    body =
      conn
      |> json_post("/api/v1/downloads", %{itemId: book.id, profile: "medium"})
      |> json_response(202)

    assert [%{"id" => id, "status" => "queued", "url" => nil} = queued] = body
    assert_schema(queued, "Download")
    assert queued["type"] == "audiobook"
    assert queued["mimeType"] == "audio/mp4"
    assert queued["fileName"] == "The First Book (64 kbps).m4b"

    # Not ready yet.
    conn |> get("/api/v1/downloads/#{id}/file") |> json_response(409)

    # Asking again is the same download.
    assert [%{"id" => ^id}] =
             conn
             |> json_post("/api/v1/downloads", %{itemId: book.id, profile: "medium"})
             |> json_response(202)

    Worker.make(id)

    ready = conn |> get("/api/v1/downloads/#{id}") |> json_response(200)
    assert_schema(ready, "Download")
    assert %{"status" => "ready", "progress" => 1.0, "sizeBytes" => size, "url" => url} = ready
    assert url == "/api/v1/downloads/#{id}/file"
    assert [^ready] = conn |> get("/api/v1/downloads") |> json_response(200)
    assert [^ready] = conn |> get("/api/v1/downloads?itemId=#{book.id}") |> json_response(200)

    whole = get(conn, url)
    assert whole.status == 200
    assert byte_size(whole.resp_body) == size
    assert get_resp_header(whole, "content-type") == ["audio/mp4"]
    assert [disposition] = get_resp_header(whole, "content-disposition")
    assert disposition =~ ~s|attachment; filename="The First Book (64 kbps).m4b"|

    # A cut-off download resumes where it stopped.
    [etag] = get_resp_header(whole, "etag")

    rest =
      conn
      |> put_req_header("range", "bytes=1000-")
      |> put_req_header("if-range", etag)
      |> get(url)

    assert rest.status == 206
    assert rest.resp_body == binary_part(whole.resp_body, 1000, size - 1000)

    assert conn
           |> put_req_header("x-csrf", "1")
           |> delete("/api/v1/downloads/#{id}")
           |> response(204)

    conn |> get("/api/v1/downloads/#{id}") |> json_response(404)
    assert conn |> get("/api/v1/downloads") |> json_response(200) == []
  end

  test "the file with a media token alone, as a background download fetches it",
       %{conn: conn, user: user, book: book} do
    [%{"id" => id}] =
      conn
      |> json_post("/api/v1/downloads", %{itemId: book.id, profile: "low"})
      |> json_response(202)

    Worker.make(id)
    token = Thalia.MediaTokens.issue({:download, id}, user.id)

    assert build_conn() |> get("/api/v1/downloads/#{id}/file?t=#{token}") |> response(200)

    # Only for that download's file.
    other = Thalia.MediaTokens.issue({:download, Ecto.UUID.generate()}, user.id)
    assert build_conn() |> get("/api/v1/downloads/#{id}/file?t=#{other}") |> json_response(401)
    assert build_conn() |> get("/api/v1/downloads/#{id}?t=#{token}") |> json_response(401)

    # Listed for an app (signed in with a bearer token), the URL carries one.
    download = Thalia.Downloads.get_download(Thalia.Accounts.Scope.for_user(user), id)

    json =
      DownloadJSON.data(download, %{token: &Thalia.MediaTokens.issue({:download, &1}, user.id)})

    assert json.url =~ ~r"\A/api/v1/downloads/#{id}/file\?t=v1\."
  end

  test "someone else's download doesn't exist", %{book: book} do
    other = Thalia.AccountsFixtures.user_fixture()
    scope = Thalia.Accounts.Scope.for_user(other)
    {:ok, download} = Thalia.Downloads.request_download(scope, book.id, :low)
    user = Thalia.AccountsFixtures.user_fixture()
    conn = log_in_user(build_conn(), user)

    conn |> get("/api/v1/downloads/#{download.id}") |> json_response(404)
    conn |> get("/api/v1/downloads/#{download.id}/file") |> json_response(404)

    conn
    |> put_req_header("x-csrf", "1")
    |> delete("/api/v1/downloads/#{download.id}")
    |> json_response(404)

    conn |> get("/api/v1/downloads/not-a-uuid") |> json_response(404)
  end

  test "bad requests", %{conn: conn, book: book} do
    assert %{"title" => title} =
             conn
             |> json_post("/api/v1/downloads", %{itemId: book.id, profile: "huge"})
             |> json_response(400)

    assert title =~ "high, medium, low"
    conn |> json_post("/api/v1/downloads", %{profile: "low"}) |> json_response(400)

    conn
    |> json_post("/api/v1/downloads", %{itemId: 999_999, profile: "low"})
    |> json_response(404)

    conn |> get("/api/v1/downloads?itemId=x") |> json_response(400)
  end

  describe "progress played offline" do
    test "is recorded when it's the latest", %{conn: conn, book: book} do
      at = DateTime.utc_now(:second) |> DateTime.add(-3600)

      body =
        conn
        |> put_req_header("content-type", "application/json")
        |> put_req_header("x-csrf", "1")
        |> put(
          "/api/v1/items/#{book.id}/progress",
          Jason.encode!(%{positionMs: 2000, playedAt: at})
        )
        |> json_response(200)

      assert_schema(body, "Item")
      assert body["watch"]["lastPlayedAt"] == DateTime.to_iso8601(at)
    end

    test "doesn't move back a position played since", %{conn: conn, user: user} do
      library =
        Thalia.MediaFixtures.library_fixture(
          :movies,
          "/m",
          ["Long (2020)/Long (2020).mkv"],
          7_200_000
        )

      movie = Repo.get_by!(Item, type: :movie, library_id: library.id)
      scope = Thalia.Accounts.Scope.for_user(user)

      {:ok, _} = Thalia.Media.report_progress(scope, movie.id, 3_000_000)
      earlier = DateTime.utc_now(:second) |> DateTime.add(-600)

      put_progress = fn body ->
        conn
        |> put_req_header("content-type", "application/json")
        |> put_req_header("x-csrf", "1")
        |> put("/api/v1/items/#{movie.id}/progress", Jason.encode!(body))
        |> json_response(200)
      end

      body = put_progress.(%{positionMs: 600_000, playedAt: earlier})
      assert body["watch"]["positionMs"] == 3_000_000

      # A report from the future counts as now.
      later = DateTime.utc_now(:second) |> DateTime.add(3600)
      body = put_progress.(%{positionMs: 3_600_000, playedAt: later})
      assert body["watch"]["positionMs"] == 3_600_000
      {:ok, last, _} = DateTime.from_iso8601(body["watch"]["lastPlayedAt"])
      assert DateTime.compare(last, later) == :lt
    end
  end
end

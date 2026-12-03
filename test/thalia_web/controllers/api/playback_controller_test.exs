defmodule ThaliaWeb.API.PlaybackControllerTest do
  @moduledoc """
  Direct play end to end: a scanned movie, a device that plays it as stored, the
  playback decision, then the file served by range. Every JSON response is
  checked against priv/openapi.yaml.
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Phoenix.LiveViewTest, only: [live: 2, has_element?: 2]
  import Thalia.AccountsFixtures

  alias Thalia.Media.{Item, MediaFile}
  alias Thalia.Repo

  @tag :tmp_dir
  test "a scanned movie plays directly, by range", %{conn: conn, tmp_dir: dir} do
    admin = admin_fixture()
    movie = Path.join(dir, "Alien (1979)/Alien (1979).mkv")
    File.mkdir_p!(Path.dirname(movie))
    File.cp!("test/fixtures/media/sample.mkv", movie)
    Thalia.Libraries.subscribe_scans()

    {:ok, library} =
      Thalia.Libraries.create_library(Thalia.Accounts.Scope.for_user(admin), %{
        "name" => "Movies",
        "type" => "movies",
        "roots" => [dir]
      })

    {:ok, _scan} = Thalia.Libraries.start_scan(Thalia.Accounts.Scope.for_user(admin), library.id)
    library_id = library.id
    assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 10_000

    [file] = Repo.all(MediaFile)
    item = Repo.get_by!(Item, type: :movie)
    codecs = for s <- file.streams, s.type in [:video, :audio], do: s.codec
    conn = log_in_user(conn, admin)

    start = fn conn, device ->
      conn
      |> put_req_header("content-type", "application/json")
      |> put_req_header("x-csrf", "1")
      |> post("/api/v1/items/#{item.id}/playback", Jason.encode!(%{device: device}))
    end

    device = %{
      name: "test",
      codecs: Map.new(codecs, &{&1, %{}}),
      directPlay: [%{container: "mkv", codecs: codecs}]
    }

    body = conn |> start.(device) |> json_response(200)
    assert_schema(body, "PlaybackResponse")
    assert %{"method" => "DIRECT", "fileId" => file_id, "url" => url} = body
    assert file_id == file.id

    # A device that plays none of it, and can't stream: 422 with the reasons.
    body = conn |> start.(%{codecs: %{"opus" => %{}}}) |> json_response(422)
    assert_schema(body, "PlaybackResponse")
    assert %{"method" => "UNPLAYABLE", "url" => nil, "reasons" => [_ | _]} = body

    body = conn |> start.(%{codecs: %{"h264" => %{"maxWidth" => "wide"}}}) |> json_response(400)
    assert_schema(body, "Error")

    # The cookie needs X-CSRF on a POST.
    body =
      conn
      |> put_req_header("content-type", "application/json")
      |> post("/api/v1/items/#{item.id}/playback", Jason.encode!(%{device: device}))
      |> json_response(403)

    assert_schema(body, "Error")

    # The URL carries a media token, so a player with nothing else can fetch it; asked not to,
    # it carries none.
    bytes = File.read!(movie)
    assert build_conn() |> get(url) |> response(200) == bytes

    # The play shows on the admin Playback page, and moves with its progress reports.
    scope = Thalia.Accounts.Scope.for_user(admin)
    {:ok, _item} = Thalia.Media.report_progress(scope, item.id, 1500)

    assert [%{method: :direct, device: "test", position_ms: 1500, state: :playing} = playing] =
             Thalia.Server.now_playing(scope)

    assert playing.item.id == item.id
    {:ok, view, _html} = live(conn, "/admin/playback")
    assert has_element?(view, "#playing-#{playing.id}")

    assert %{"url" => "/api/v1/files/" <> _ = plain} =
             conn
             |> put_req_header("content-type", "application/json")
             |> put_req_header("x-csrf", "1")
             |> post(
               "/api/v1/items/#{item.id}/playback",
               Jason.encode!(%{device: device, mediaTokens: false})
             )
             |> json_response(200)

    refute plain =~ "?"
    assert build_conn() |> get(plain) |> json_response(401)

    whole = get(conn, url)
    assert response(whole, 200) == bytes
    assert get_resp_header(whole, "accept-ranges") == ["bytes"]
    assert get_resp_header(whole, "content-type") == ["video/x-matroska"]
    [etag] = get_resp_header(whole, "etag")

    part = conn |> put_req_header("range", "bytes=100-199") |> get(url)
    assert response(part, 206) == binary_part(bytes, 100, 100)
    assert get_resp_header(part, "content-range") == ["bytes 100-199/#{byte_size(bytes)}"]

    # If-Range with an old version's tag: the whole (new) file.
    stale =
      conn |> put_req_header("range", "bytes=100-199") |> put_req_header("if-range", ~s("0-0"))

    assert stale |> get(url) |> response(200) == bytes

    assert conn |> put_req_header("if-none-match", etag) |> get(url) |> response(304) == ""

    past_end = conn |> put_req_header("range", "bytes=#{byte_size(bytes)}-") |> get(url)
    assert_schema(json_response(past_end, 416), "Error")
    assert get_resp_header(past_end, "content-range") == ["bytes */#{byte_size(bytes)}"]

    File.rm!(movie)
    assert_schema(conn |> get(url) |> json_response(404), "Error")
  end
end

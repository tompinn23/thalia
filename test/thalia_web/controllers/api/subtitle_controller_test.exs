defmodule ThaliaWeb.API.SubtitleControllerTest do
  @moduledoc """
  Subtitles end to end: a scanned movie with an embedded SubRip track and a Windows-1252
  subtitle file beside it, served as SubRip and WebVTT, UTF-8, and named in the playback
  response. Needs the ffmpeg build (`config :thalia, :ffmpeg`).
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures

  alias Thalia.Media.{Item, MediaFile}
  alias Thalia.Repo

  @moduletag :tmp_dir

  setup %{conn: conn, tmp_dir: dir} do
    movie = Path.join(dir, "Alien (1979)/Alien (1979).mkv")
    File.mkdir_p!(Path.dirname(movie))
    File.cp!("test/fixtures/media/sample.mkv", movie)
    # "Café 5 €" in Windows-1252: é is 0xE9, € is 0x80.
    File.write!(
      Path.join(dir, "Alien (1979)/Alien (1979).fr.srt"),
      "1\r\n00:00:00,500 --> 00:00:01,500\r\nCaf\xE9 5 \x80\r\n"
    )

    admin = admin_fixture()
    scope = Thalia.Accounts.Scope.for_user(admin)
    Thalia.Libraries.subscribe_scans()

    {:ok, library} =
      Thalia.Libraries.create_library(scope, %{
        "name" => "Movies",
        "type" => "movies",
        "roots" => [dir]
      })

    {:ok, _scan} = Thalia.Libraries.start_scan(scope, library.id)
    library_id = library.id
    assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 10_000

    [file] = Repo.all(MediaFile)
    %{conn: log_in_user(conn, admin), media_file: file, item: Repo.get_by!(Item, type: :movie)}
  end

  test "an embedded SubRip track, as SubRip and WebVTT", %{conn: conn, media_file: file} do
    # Stream 3 is the fixture's forced English SubRip track.
    srt = conn |> get("/api/v1/files/#{file.id}/subtitles/3.srt")
    assert response(srt, 200) =~ "Hello"
    assert get_resp_header(srt, "content-type") == ["application/x-subrip; charset=utf-8"]

    vtt = conn |> get("/api/v1/files/#{file.id}/subtitles/3.vtt") |> response(200)
    assert vtt =~ ~r/\AWEBVTT/
    assert vtt =~ "World"

    assert_schema(
      conn |> get("/api/v1/files/#{file.id}/subtitles/9.srt") |> json_response(404),
      "Error"
    )

    assert_schema(
      conn |> get("/api/v1/files/#{file.id}/subtitles/3.txt") |> json_response(404),
      "Error"
    )
  end

  test "a subtitle file beside the media, decoded to UTF-8", %{conn: conn, media_file: file} do
    # Numbered after the file's own four streams.
    assert conn |> get("/api/v1/files/#{file.id}/subtitles/4.srt") |> response(200) =~ "Café 5 €"

    vtt = conn |> get("/api/v1/files/#{file.id}/subtitles/4.vtt") |> response(200)
    assert vtt =~ ~r/\AWEBVTT/
    assert vtt =~ "Café 5 €"
  end

  test "the playback response names the subtitle's URL", %{
    conn: conn,
    media_file: file,
    item: item
  } do
    codecs = for s <- file.streams, s.type in [:video, :audio], do: s.codec

    device = %{
      codecs: Map.new(codecs ++ ["webvtt"], &{&1, %{}}),
      directPlay: [%{container: "mkv", codecs: codecs}],
      subtitles: %{convert: true}
    }

    body =
      conn
      |> put_req_header("content-type", "application/json")
      |> put_req_header("x-csrf", "1")
      |> post(
        "/api/v1/items/#{item.id}/playback",
        Jason.encode!(%{subtitleStream: 3, device: device})
      )
      |> json_response(200)

    assert_schema(body, "PlaybackResponse")

    assert %{"delivery" => "CONVERT", "format" => "vtt", "url" => url, "fonts" => []} =
             body["subtitle"]

    # With its media token, so a player handed only the URL can load it.
    assert build_conn() |> get(url) |> response(200) =~ "Hello"
  end
end

defmodule ThaliaWeb.API.BurnTextTest do
  @moduledoc """
  A typeset ASS track (signs, here a moving one) played on a device that burns those in, as the
  iOS app's AVPlayer profile asks: the track is measured, then painted into a transcode by
  libass, with the run seeked past its start so the timestamps are shifted. Needs the ffmpeg
  build, with libx264 and libass.
  """
  use ThaliaWeb.ConnCase

  import Thalia.AccountsFixtures

  alias Thalia.Media.Item
  alias Thalia.Repo

  @moduletag :tmp_dir

  @ass """
  [Script Info]
  ScriptType: v4.00+
  PlayResX: 320
  PlayResY: 180

  [V4+ Styles]
  Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
  Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,2,10,10,10,1

  [Events]
  Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
  Dialogue: 0,0:00:00.00,0:00:16.00,Default,,0,0,0,,{\\move(10,10,200,150)}A sign
  """

  test "a typeset ASS track is burned into the video", %{conn: conn, tmp_dir: dir} do
    movie = Path.join(dir, "Clip (2020)/Clip (2020).mkv")
    File.mkdir_p!(Path.dirname(movie))
    ass = Path.join(dir, "sign.ass")
    File.write!(ass, @ass)

    {:ok, _} =
      Thalia.FFmpeg.run(
        ~w(-hide_banner -loglevel error -y
           -f lavfi -i testsrc2=size=320x180:rate=24:duration=16) ++
          ["-i", ass] ++
          ~w(-map 0:v -map 1:s -c:v libx264 -preset ultrafast -g 48 -pix_fmt yuv420p -c:s ass) ++
          [movie],
        60_000,
        nil,
        fn _line, acc -> acc end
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
    item = Repo.get_by!(Item, type: :movie)

    # The iOS app's AVPlayer profile, trimmed to what this file needs: WebVTT it would get the
    # track converted to, were it not typeset.
    device = %{
      name: "AVPlayer",
      codecs: %{h264: %{}, webvtt: %{}},
      streaming: %{protocol: "hls", segments: ["fmp4"], codecs: ["h264"]},
      subtitles: %{convert: true, burn: true, burnText: "typeset"}
    }

    conn = log_in_user(conn, admin)

    body =
      conn
      |> put_req_header("content-type", "application/json")
      |> put_req_header("x-csrf", "1")
      |> post(
        "/api/v1/items/#{item.id}/playback",
        Jason.encode!(%{device: device, subtitleStream: 1, startMs: 7_000})
      )
      |> json_response(200)

    assert %{"method" => "TRANSCODE", "url" => url, "subtitle" => subtitle} = body
    assert %{"streamIndex" => 1, "delivery" => "BURN"} = subtitle

    # 6 s segments: 7 s is in the second, so the run seeks to 6 s and shifts the timestamps.
    base = url |> String.replace(~r/\?.*/, "") |> Path.dirname()
    assert conn |> get("#{base}/index.m3u8") |> response(200) =~ "1.m4s"
    assert byte_size(conn |> get("#{base}/1.m4s") |> response(200)) > 0
  end
end

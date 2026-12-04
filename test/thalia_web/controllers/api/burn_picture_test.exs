defmodule ThaliaWeb.API.BurnPictureTest do
  @moduledoc """
  A PGS (Blu-ray) subtitle played on a device that can't show it, as the iOS app's AVPlayer
  profile: burned in, with its canvas (larger than the video, as 1080p subtitles under 4K are
  smaller) measured from its first picture and saved, so ffmpeg is told it up front. On a GPU
  whose overlay works here it goes on there, else in system memory; either way the run must
  make a segment. Needs the ffmpeg build, with libx264.
  """
  use ThaliaWeb.ConnCase

  import Thalia.AccountsFixtures

  alias Thalia.Media.{Item, MediaFile}
  alias Thalia.Repo

  @moduletag :tmp_dir

  test "a PGS subtitle is burned in on its own canvas", %{conn: conn, tmp_dir: dir} do
    movie = Path.join(dir, "Clip (2020)/Clip (2020).mkv")
    File.mkdir_p!(Path.dirname(movie))
    sup = Path.join(dir, "subs.sup")

    # Display sets on a 1920x1080 canvas: a presentation composition segment and an end
    # segment each, as a .sup file has them.
    segment = fn pts, type, data ->
      <<"PG", pts::32, pts::32, type, byte_size(data)::16, data::binary>>
    end

    composition = <<1920::16, 1080::16, 0x10, 1::16, 0x80, 0, 0, 0>>

    File.write!(
      sup,
      for s <- [1, 3, 5], into: "" do
        segment.(s * 90_000, 0x16, composition) <> segment.(s * 90_000, 0x80, "")
      end
    )

    {:ok, _} =
      Thalia.FFmpeg.run(
        ~w(-hide_banner -loglevel error -y -f lavfi -i testsrc2=size=320x180:rate=24:duration=8) ++
          ["-i", sup] ++
          ~w(-map 0 -map 1 -c:v libx264 -preset ultrafast -g 48 -pix_fmt yuv420p -c:s copy) ++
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

    device = %{
      name: "AVPlayer",
      codecs: %{h264: %{}, webvtt: %{}},
      streaming: %{protocol: "hls", segments: ["fmp4"], codecs: ["h264"]},
      subtitles: %{convert: true, burn: true}
    }

    conn = log_in_user(conn, admin)

    body =
      conn
      |> put_req_header("content-type", "application/json")
      |> put_req_header("x-csrf", "1")
      |> post(
        "/api/v1/items/#{item.id}/playback",
        Jason.encode!(%{device: device, subtitleStream: 1})
      )
      |> json_response(200)

    assert %{"method" => "TRANSCODE", "url" => url, "subtitle" => subtitle} = body
    assert %{"streamIndex" => 1, "delivery" => "BURN"} = subtitle

    [file] = Repo.all(MediaFile)
    assert %{width: 1920, height: 1080} = Enum.find(file.streams, &(&1.stream_index == 1))

    base = url |> String.replace(~r/\?.*/, "") |> Path.dirname()
    assert conn |> get("#{base}/index.m3u8") |> response(200) =~ "0.m4s"
    assert byte_size(conn |> get("#{base}/0.m4s") |> response(200)) > 0
  end
end

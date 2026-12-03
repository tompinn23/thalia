defmodule ThaliaWeb.API.HevcRemuxTest do
  @moduledoc """
  An HEVC file remuxed for an Apple player: the copied video is tagged hvc1, which AVPlayer
  needs in HLS fMP4 (the MP4 muxer would write hev1). Needs the ffmpeg build, with libx265.
  """
  use ThaliaWeb.ConnCase

  import Thalia.AccountsFixtures

  alias Thalia.Media.Item
  alias Thalia.Repo

  @moduletag :tmp_dir

  test "copied HEVC is tagged hvc1", %{conn: conn, tmp_dir: dir} do
    movie = Path.join(dir, "Clip (2020)/Clip (2020).mkv")
    File.mkdir_p!(Path.dirname(movie))

    {:ok, _} =
      Thalia.FFmpeg.run(
        ~w(-hide_banner -loglevel error -y
           -f lavfi -i testsrc2=size=320x180:rate=24:duration=4
           -f lavfi -i sine=frequency=440:sample_rate=48000:duration=4
           -c:v libx265 -preset ultrafast -x265-params keyint=48:min-keyint=48:log-level=error
           -pix_fmt yuv420p -c:a aac -ac 2) ++ [movie],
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

    # What the iOS app sends, trimmed to what this file needs.
    device = %{
      name: "AVPlayer",
      codecs: %{hevc: %{}, aac: %{}},
      streaming: %{protocol: "hls", segments: ["fmp4", "ts"], codecs: ["hevc", "aac"]}
    }

    conn = log_in_user(conn, admin)

    body =
      conn
      |> put_req_header("content-type", "application/json")
      |> put_req_header("x-csrf", "1")
      |> post("/api/v1/items/#{item.id}/playback", Jason.encode!(%{device: device}))
      |> json_response(200)

    assert %{"method" => "REMUX", "url" => url} = body
    init = conn |> get("#{Path.dirname(url)}/init.mp4") |> response(200)
    assert init =~ "hvc1"
    refute init =~ "hev1"
  end
end

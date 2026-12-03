defmodule ThaliaWeb.API.ToneMapTest do
  @moduledoc """
  An HDR10 film for a device that only shows SDR: transcoded and tone mapped, on the GPU where
  a tone mapper works here (libplacebo on Vulkan, Quick Sync's on Quick Sync), else zscale on
  the CPU. Whichever this machine has, the run must make a segment. Needs the ffmpeg build,
  with libx265.
  """
  use ThaliaWeb.ConnCase

  import Thalia.AccountsFixtures

  alias Thalia.Media.Item
  alias Thalia.Repo

  @moduletag :tmp_dir

  test "HDR10 is tone mapped for an SDR device", %{conn: conn, tmp_dir: dir} do
    movie = Path.join(dir, "Clip (2020)/Clip (2020).mkv")
    File.mkdir_p!(Path.dirname(movie))

    # 10-bit HEVC tagged as HDR10 (PQ, BT.2020), which is all tone mapping looks at. The tags
    # go on the frames: ffmpeg's encoder takes them from there.
    {:ok, _} =
      Thalia.FFmpeg.run(
        ~w(-hide_banner -loglevel error -y
           -f lavfi -i testsrc2=size=320x180:rate=24:duration=4
           -vf setparams=color_primaries=bt2020:color_trc=smpte2084:colorspace=bt2020nc
           -c:v libx265 -preset ultrafast -pix_fmt yuv420p10le
           -x265-params keyint=48:min-keyint=48:log-level=error) ++ [movie],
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
    [file] = Repo.preload(item, :files).files
    assert Enum.find(file.streams, &(&1.type == :video)).dynamic_range == :hdr10

    # An SDR-only H.264 player: the HEVC has to be transcoded, and its HDR tone mapped.
    device = %{
      name: "SDR TV",
      codecs: %{h264: %{maxBitDepth: 8, dynamicRange: ["SDR"]}},
      streaming: %{protocol: "hls", segments: ["fmp4"], codecs: ["h264"]}
    }

    conn = log_in_user(conn, admin)

    body =
      conn
      |> put_req_header("content-type", "application/json")
      |> put_req_header("x-csrf", "1")
      |> post("/api/v1/items/#{item.id}/playback", Jason.encode!(%{device: device}))
      |> json_response(200)

    assert %{"method" => "TRANSCODE", "url" => url} = body
    base = url |> String.replace(~r/\?.*/, "") |> Path.dirname()
    assert conn |> get("#{base}/index.m3u8") |> response(200) =~ "0.m4s"
    assert byte_size(conn |> get("#{base}/0.m4s") |> response(200)) > 0
  end
end

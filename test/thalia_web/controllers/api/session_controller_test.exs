defmodule ThaliaWeb.API.SessionControllerTest do
  @moduledoc """
  Remux and transcode end to end: a scanned movie, a device that can't play it as stored, the
  playback decision starting an HLS session, then its playlists and every segment fetched as a
  player would, and the session closed. Needs the ffmpeg build (`config :thalia, :ffmpeg`).
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures

  alias Thalia.Media.Item
  alias Thalia.Repo

  @moduletag :tmp_dir

  # 14 s of 640x360 H.264 with a keyframe every 2 s, and stereo AAC, in Matroska: no browser
  # plays that as a file.
  setup %{tmp_dir: dir} do
    movie = Path.join(dir, "Clip (2020)/Clip (2020).mkv")
    File.mkdir_p!(Path.dirname(movie))

    {:ok, _} =
      Thalia.FFmpeg.run(
        ~w(-hide_banner -loglevel error -y
           -f lavfi -i testsrc2=size=640x360:rate=24:duration=14
           -f lavfi -i sine=frequency=440:sample_rate=48000:duration=14
           -c:v libx264 -preset ultrafast -g 48 -keyint_min 48 -sc_threshold 0 -pix_fmt yuv420p
           -c:a aac -ac 2) ++ [movie],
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

    assert_receive {:scan,
                    %{
                      library_id: ^library_id,
                      status: :completed,
                      keyframes_total: 1,
                      keyframes_done: 1
                    }},
                   10_000

    # The scan read where the keyframes really are, for a remux to cut at: from Matroska's
    # Cues, which the remux then checks against what ffmpeg cuts.
    assert [%{keyframes_ms: [0, 2000, 4000, 6000, 8000, 10000, 12000], source: :index}] =
             Repo.all(Thalia.Media.FileKeyframes)

    %{admin: admin, item: Repo.get_by!(Item, type: :movie)}
  end

  defp start(conn, item, device) do
    conn
    |> put_req_header("content-type", "application/json")
    |> put_req_header("x-csrf", "1")
    |> post("/api/v1/items/#{item.id}/playback", Jason.encode!(%{device: device}))
    |> json_response(200)
  end

  # Fetches the master and media playlists and every segment, as a player would; returns the
  # master playlist and the segment names.
  defp play(conn, url) do
    master = conn |> get(url) |> response(200)
    assert master =~ "#EXT-X-STREAM-INF:"
    base = Path.dirname(url)
    media = conn |> get("#{base}/index.m3u8") |> response(200)
    assert media =~ "#EXT-X-ENDLIST"
    assert conn |> get("#{base}/init.mp4") |> response(200) != ""
    segments = for line <- String.split(media, "\n"), String.ends_with?(line, ".m4s"), do: line

    # The last one first: a seek, which starts a run there.
    for name <- Enum.reverse(segments) do
      assert byte_size(conn |> get("#{base}/#{name}") |> response(200)) > 0, name
    end

    {master, segments}
  end

  @streaming %{protocol: "hls", segments: ["fmp4"], codecs: ["h264", "aac"]}

  test "a remux copies the streams into segments cut at the keyframes", %{conn: conn} = context do
    conn = log_in_user(conn, context.admin)
    device = %{name: "test", codecs: %{h264: %{}, aac: %{}}, streaming: @streaming}

    body = start(conn, context.item, device)
    assert_schema(body, "PlaybackResponse")
    assert %{"method" => "REMUX", "session" => session, "url" => url} = body

    {master, segments} = play(conn, url)
    assert master =~ "RESOLUTION=640x360"
    # Keyframes every 2 s, which is the shortest segment a remux's playlist offers.
    assert length(segments) == 7

    assert conn
           |> put_req_header("x-csrf", "1")
           |> delete("/api/v1/sessions/#{session}")
           |> response(204)

    assert_schema(conn |> get(url) |> json_response(404), "Error")
  end

  test "a remux whose index left out a keyframe reads the packets and plays on",
       %{conn: conn} = context do
    # An index without the keyframe at 4 s: ffmpeg cuts there anyway, so the run from 2 s
    # cuts a segment shorter than the index says.
    Repo.update_all(Thalia.Media.FileKeyframes,
      set: [keyframes_ms: [0, 2000, 6000, 8000, 10000, 12000]]
    )

    conn = log_in_user(conn, context.admin)
    device = %{name: "test", codecs: %{h264: %{}, aac: %{}}, streaming: @streaming}
    %{"method" => "REMUX", "url" => url} = start(conn, context.item, device)

    # Every segment of the playlist the player was given is served, the one from 2 s to 6 s
    # included, though the session now cuts at 4 s as well.
    {_master, segments} = play(conn, url)
    assert length(segments) == 6

    assert [%{keyframes_ms: [0, 2000, 4000, 6000, 8000, 10000, 12000], source: :packets}] =
             Repo.all(Thalia.Media.FileKeyframes)
  end

  test "a transcode encodes to what the device takes, on a 6 s grid", %{conn: conn} = context do
    conn = log_in_user(conn, context.admin)
    device = %{name: "small", codecs: %{h264: %{maxWidth: 320}, aac: %{}}, streaming: @streaming}

    body = start(conn, context.item, device)
    assert_schema(body, "PlaybackResponse")
    assert %{"method" => "TRANSCODE", "url" => url, "reasons" => [reason | _]} = body
    assert reason =~ "width 640 is over 320"

    {master, segments} = play(conn, url)
    # High profile at level 1.2: 320x180 at 24 fps.
    assert master =~ ~s(CODECS="avc1.64000c,mp4a.40.2")
    assert master =~ "RESOLUTION=320x180"
    assert segments == ["0.m4s", "1.m4s", "2.m4s"]

    # Someone else's session doesn't exist for them (without the owner's media token).
    other = conn |> recycle() |> log_in_user(user_fixture())
    assert other |> get(String.replace(url, ~r/\?.*/, "")) |> json_response(404)
  end

  test "a player handed only the URL follows its media token through the playlists",
       %{conn: conn} = context do
    device = %{name: "tv", codecs: %{h264: %{}, aac: %{}}, streaming: @streaming}
    %{"url" => url} = conn |> log_in_user(context.admin) |> start(context.item, device)
    assert url =~ ~r"\?t=v1\."

    # No cookie, no Authorization header: only what the URLs carry.
    player = build_conn()
    base = url |> String.replace(~r/\?.*/, "") |> Path.dirname()

    uris = fn playlist ->
      for line <- String.split(playlist, "\n"), line =~ ~r"\A[^#].*\?t=", do: line
    end

    [media_uri] = player |> get(url) |> response(200) |> uris.()
    media = player |> get("#{base}/#{media_uri}") |> response(200)
    [init_uri] = Regex.run(~r/#EXT-X-MAP:URI="([^"]+)"/, media, capture: :all_but_first)
    assert player |> get("#{base}/#{init_uri}") |> response(200) != ""
    segments = uris.(media)
    assert length(segments) == 7
    for uri <- segments, do: assert(player |> get("#{base}/#{uri}") |> response(200) != "")

    # The token opens this session's files only, and only as it was issued.
    token = url |> URI.parse() |> Map.fetch!(:query) |> URI.decode_query() |> Map.fetch!("t")

    assert_schema(
      player |> get("/api/v1/libraries/1/items?t=#{token}") |> json_response(401),
      "Error"
    )

    assert player |> get("/api/v1/files/1/stream?t=#{token}") |> json_response(401)
    tampered = String.replace(token, ~r/\.(\d+)\./, ".999.", global: false)
    assert player |> get("#{base}/index.m3u8?t=#{tampered}") |> json_response(401)
  end
end

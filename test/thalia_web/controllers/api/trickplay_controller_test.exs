defmodule ThaliaWeb.API.TrickplayControllerTest do
  @moduledoc """
  Trickplay end to end: the nightly window queues an auto-trickplay library's scanned file,
  ffmpeg and libvips make the sheets, and the API serves them. Needs ffmpeg (`config :thalia, :ffmpeg`).
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures

  setup do
    trickplay = Application.get_env(:thalia, :trickplay)
    # sample.mkv is 2 s long: frames at 0 s and 1 s, in one 3x1 sheet whose last slot is
    # black. Its one I-frame isn't an IDR, which keyframes-only decoding skips.
    Application.put_env(:thalia, :trickplay,
      interval_seconds: 1,
      width: 160,
      columns: 3,
      rows: 1,
      keyframes_only: false
    )

    on_exit(fn -> Application.put_env(:thalia, :trickplay, trickplay) end)
  end

  @tag :tmp_dir
  test "a scanned file gets thumbnails, served by the API", %{conn: conn, tmp_dir: dir} do
    admin = admin_fixture()
    scope = Thalia.Accounts.Scope.for_user(admin)
    movie = Path.join(dir, "Alien (1979)/Alien (1979).mkv")
    File.mkdir_p!(Path.dirname(movie))
    File.cp!("test/fixtures/media/sample.mkv", movie)
    Thalia.Trickplay.Queue.subscribe()
    Thalia.Libraries.subscribe_scans()

    {:ok, library} =
      Thalia.Libraries.create_library(scope, %{
        "name" => "Movies",
        "type" => "movies",
        "roots" => [dir],
        "auto_trickplay" => "true"
      })

    {:ok, _scan} = Thalia.Libraries.start_scan(scope, library.id)
    library_id = library.id
    assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 10_000
    [file] = Thalia.Repo.all(Thalia.Media.MediaFile)
    file_id = file.id

    # Scans queue nothing: the window opening does.
    assert %{queued: 0, running: []} = Thalia.Trickplay.Queue.status()
    assert Thalia.Trickplay.Queue.queue_due() == 1
    assert_receive {:trickplay, ^file_id, :made}, 30_000

    conn = log_in_user(conn, admin)
    manifest = conn |> get("/api/v1/files/#{file.id}/trickplay") |> json_response(200)
    assert_schema(manifest, "TrickplayManifest")

    assert %{"width" => 160, "height" => 90, "thumbnailCount" => 2, "intervalMs" => 1000} =
             manifest

    assert [sheet] = manifest["sheets"]
    assert {480, 90} = jpeg_size(conn |> get(sheet) |> response(200))
    assert conn |> get("/api/v1/files/#{file.id}/trickplay/1.jpg") |> json_response(404)

    # Already made: queueing it again queues nothing
    assert {:ok, 0} = Thalia.Libraries.queue_trickplay(scope, library.id)
  end

  test "a file without thumbnails is a 404", %{conn: conn} do
    conn = log_in_user(conn, admin_fixture())
    assert_schema(conn |> get("/api/v1/files/999/trickplay") |> json_response(404), "Error")
  end

  # The size from a JPEG's start-of-frame marker
  defp jpeg_size(<<0xFF, 0xD8, rest::binary>>), do: segments(rest)

  defp segments(<<0xFF, marker, _len::16, _p, h::16, w::16, _::binary>>)
       when marker in 0xC0..0xC3,
       do: {w, h}

  defp segments(<<0xFF, _marker, len::16, rest::binary>>),
    do: segments(binary_part(rest, len - 2, byte_size(rest) - len + 2))
end

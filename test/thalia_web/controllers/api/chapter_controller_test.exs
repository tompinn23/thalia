defmodule ThaliaWeb.API.ChapterControllerTest do
  @moduledoc """
  A real file's chapters and their pictures, made with the ffmpeg build. The background queue
  is off in tests, so the pictures are made here.
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures

  alias Thalia.ChapterImages
  alias Thalia.Media.MediaFile
  alias Thalia.Repo

  @moduletag :tmp_dir

  # Three chapters, the last past the video's end, so it gets no picture.
  @metadata """
  ;FFMETADATA1
  [CHAPTER]
  TIMEBASE=1/1000
  START=0
  END=3000
  title=Opening
  [CHAPTER]
  TIMEBASE=1/1000
  START=3000
  END=6000
  [CHAPTER]
  TIMEBASE=1/1000
  START=60000
  END=70000
  """

  test "a file's chapters, in order, with pictures once made", %{conn: conn, tmp_dir: dir} do
    movie = Path.join(dir, "Clip (2020)/Clip (2020).mkv")
    File.mkdir_p!(Path.dirname(movie))
    metadata = Path.join(dir, "chapters.txt")
    File.write!(metadata, @metadata)

    {:ok, _} =
      Thalia.FFmpeg.run(
        ~w(-hide_banner -loglevel error -y -f lavfi -i testsrc2=size=320x180:rate=24:duration=6) ++
          ["-i", metadata] ++
          ~w(-map 0:v -map_chapters 1 -c:v libx264 -preset ultrafast -pix_fmt yuv420p) ++ [movie],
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
    file = Repo.one!(MediaFile)
    conn = log_in_user(conn, admin)
    url = "/api/v1/files/#{file.id}/chapters?mediaTokens=true"

    body = conn |> get(url) |> json_response(200)
    assert_schema(body, "Chapters")

    assert [
             %{"index" => 0, "title" => "Opening", "startMs" => 0, "image" => nil},
             %{"index" => 1, "startMs" => 3000, "endMs" => 6000, "image" => nil},
             %{"index" => 2, "image" => nil}
           ] = body["chapters"]

    assert :ok = ChapterImages.generate(file)

    body = conn |> get(url) |> json_response(200)
    assert_schema(body, "Chapters")
    assert [%{"image" => first}, %{"image" => second}, %{"image" => nil}] = body["chapters"]

    # As a player without an Authorization header fetches them.
    player = Phoenix.ConnTest.build_conn()

    for image <- [first, second] do
      assert byte_size(player |> get(image) |> response(200)) > 0
    end

    assert player |> get(String.replace(first, "0.jpg", "2.jpg")) |> json_response(404)
    assert_schema(conn |> get("/api/v1/files/0/chapters") |> json_response(404), "Error")
  end
end

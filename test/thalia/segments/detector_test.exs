defmodule Thalia.Segments.DetectorTest do
  @moduledoc """
  Segment detection end to end: files made by ffmpeg are scanned, looked through, and served by
  the API. Needs an ffmpeg with chromaprint (`config :thalia, :ffmpeg`).
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures
  import Ecto.Query

  alias Thalia.Accounts.Scope
  alias Thalia.Media.MediaFile
  alias Thalia.Repo
  alias Thalia.Segments.{Analysis, Detector, Segment}

  @tag :tmp_dir
  test "a movie's credits from its chapter titles, served by the API", %{conn: conn, tmp_dir: dir} do
    admin = admin_fixture()
    movie = Path.join(dir, "Alien (1979)/Alien (1979).mkv")
    File.mkdir_p!(Path.dirname(movie))

    chapters = Path.join(dir, "chapters.txt")

    File.write!(chapters, """
    ;FFMETADATA1
    [CHAPTER]
    TIMEBASE=1/1000
    START=0
    END=40000
    title=The Nostromo
    [CHAPTER]
    TIMEBASE=1/1000
    START=40000
    END=60000
    title=End Credits
    """)

    ffmpeg!(
      ["-f", "lavfi", "-i", "color=c=black:s=64x36:r=1:d=60", "-i", chapters] ++
        ["-map", "0:v", "-map_chapters", "1", "-c:v", "libx264", "-preset", "ultrafast", movie]
    )

    library = scan!(admin, "movies", dir)

    assert [%MediaFile{chapters: [_, %{title: "End Credits", start_ms: 40_000}]} = file] =
             Repo.all(MediaFile)

    assert %{files: 1, segments: 1} = Detector.analyse(library.id, fn _, _, _, _ -> :ok end)
    # Looked through: nothing to do the second time
    assert %{files: 0} = Detector.analyse(library.id, fn _, _, _, _ -> :ok end)
    assert Repo.aggregate(Analysis, :count) == 1

    segments =
      conn |> log_in_user(admin) |> get("/api/v1/files/#{file.id}/segments") |> json_response(200)

    assert [%{"type" => "credits", "startMs" => 40_000, "endMs" => 60_000} = segment] = segments
    assert_schema(segment, "Segment")
  end

  @tag :tmp_dir
  test "episodes' shared intro from their audio", %{tmp_dir: dir} do
    # Each 150 s: the same 30 s of noise, then a tone of its own.
    for n <- 1..3 do
      episode = Path.join(dir, "Show/Season 01/Show - S01E0#{n}.mkv")
      File.mkdir_p!(Path.dirname(episode))

      audio =
        "anoisesrc=d=30:seed=7:c=pink:a=0.5[a];" <>
          "aevalsrc='0.4*sin(2*PI*(#{200 + 100 * n}+80*sin(2*PI*t/#{3 + n}))*t)':d=120:s=44100[b];" <>
          "[a][b]concat=n=2:v=0:a=1[out]"

      ffmpeg!(
        ["-f", "lavfi", "-i", "color=c=black:s=64x36:r=1:d=150", "-filter_complex", audio] ++
          ["-map", "0:v", "-map", "[out]", "-c:v", "libx264", "-preset", "ultrafast"] ++
          ["-c:a", "aac", "-shortest", episode]
      )
    end

    library = scan!(admin_fixture(), "shows", dir)

    assert %{files: 3, seasons: 1} = Detector.analyse(library.id, fn _, _, _, _ -> :ok end)
    intros = Repo.all(from s in Segment, where: s.type == :intro)
    assert length(intros) == 3

    for intro <- intros do
      assert %{source: :fingerprint, confidence: 0.8} = intro
      assert intro.start_ms < 5_000, "intro starts at #{intro.start_ms} ms"
      assert intro.end_ms in 27_000..34_000, "intro ends at #{intro.end_ms} ms"
    end
  end

  defp ffmpeg!(args) do
    {output, status} =
      System.cmd(Thalia.FFmpeg.executable(), ["-v", "error", "-y" | args], stderr_to_stdout: true)

    assert status == 0, output
  end

  # Scans run in the app-wide scanner: wait for it, so its writes end inside this test.
  defp scan!(admin, type, dir) do
    scope = Scope.for_user(admin)

    {:ok, library} =
      Thalia.Libraries.create_library(scope, %{"name" => type, "type" => type, "roots" => [dir]})

    Thalia.Libraries.subscribe_scans()
    {:ok, _scan} = Thalia.Libraries.start_scan(scope, library.id)
    library_id = library.id
    assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 10_000
    library
  end
end

defmodule Thalia.Scanner.SidecarsTest do
  use Thalia.DataCase

  import Thalia.AccountsFixtures

  alias Thalia.Accounts.Scope
  alias Thalia.Media.SubtitleFile
  alias Thalia.Scanner.Sidecars

  @movie %{"/lib/Amélie (2001)/Amélie (2001).mkv" => 7}

  defp only(videos, subtitle) do
    found = %{path: "/lib/" <> subtitle, size: 10, mtime: ~U[2026-01-01 00:00:00Z]}
    assert [matched] = Sidecars.match(videos, [found])
    matched
  end

  describe "match/2" do
    test "reads language and flags from the name" do
      assert %{file_id: 7, codec: "subrip", language: nil, title: nil} =
               only(@movie, "Amélie (2001)/Amélie (2001).srt")

      assert %{codec: "ass", language: "fre", forced: true, default: false} =
               only(@movie, "Amélie (2001)/Amélie (2001).fr.forced.ass")

      assert %{language: "ger", default: true} =
               only(@movie, "Amélie (2001)/Amélie (2001).German.default.srt")

      assert %{language: "ger"} = only(@movie, "Amélie (2001)/Amélie (2001).deu.srt")

      assert %{language: "eng", codec: "webvtt"} =
               only(@movie, "Amélie (2001)/Amélie (2001).eng.vtt")

      assert %{language: "por"} = only(@movie, "Amélie (2001)/Amélie (2001).pt-BR.srt")
    end

    test "hearing impaired, and titles" do
      assert %{language: "eng", title: "SDH"} =
               only(@movie, "Amélie (2001)/Amélie (2001).en.sdh.srt")

      # Bazarr's: hi after a language
      assert %{language: "eng", title: "SDH"} =
               only(@movie, "Amélie (2001)/Amélie (2001).en.hi.srt")

      # Alone, hi is Hindi
      assert %{language: "hin", title: nil} = only(@movie, "Amélie (2001)/Amélie (2001).hi.srt")

      assert %{title: "Director's Commentary"} =
               only(@movie, "Amélie (2001)/Amélie (2001).en.Director's Commentary.srt")
    end

    test "episodes in one folder get their own, and a loose subtitle among them none" do
      season = %{
        "/lib/Show/Season 01/Show - S01E01.mkv" => 1,
        "/lib/Show/Season 01/Show - S01E02.mkv" => 2
      }

      assert %{file_id: 2} = only(season, "Show/Season 01/Show - S01E02.en.srt")

      loose = %{path: "/lib/Show/Season 01/English.srt", size: 1, mtime: ~U[2026-01-01 00:00:00Z]}
      assert Sidecars.match(season, [loose]) == []
    end

    test "the longest matching name wins" do
      cuts = %{"/lib/M/Movie.mkv" => 1, "/lib/M/Movie.Extended.mkv" => 2}

      assert %{file_id: 2} = only(cuts, "M/Movie.Extended.en.srt")
      assert %{file_id: 1} = only(cuts, "M/Movie.en.srt")
    end

    test "Subs folders, where the leading number is only an ordinal" do
      assert %{file_id: 7, language: "eng", title: nil} =
               only(@movie, "Amélie (2001)/Subs/2_English.srt")

      season = %{"/lib/S/Season 01/Show.S01E01.mkv" => 1, "/lib/S/Season 01/Show.S01E02.mkv" => 2}

      assert %{file_id: 2, language: "fre"} =
               only(season, "S/Season 01/Subs/Show.S01E02/3_French.srt")
    end

    test "a lone video takes any subtitle beside it" do
      assert %{file_id: 7, language: "fre"} = only(@movie, "Amélie (2001)/french.srt")
    end
  end

  @tag :tmp_dir
  test "a scan keeps subtitle_files in line with the files beside the videos", %{tmp_dir: dir} do
    scope = Scope.for_user(admin_fixture())
    video = Path.join(dir, "Amélie (2001)/Amélie (2001).mkv")
    File.mkdir_p!(Path.dirname(video))
    File.cp!("test/fixtures/media/sample.mkv", video)
    english = Path.rootname(video) <> ".en.srt"
    french = Path.rootname(video) <> ".fr.forced.srt"
    File.write!(english, "1\n00:00:01,000 --> 00:00:02,000\nHello\n")
    File.write!(french, "1\n00:00:01,000 --> 00:00:02,000\nBonjour\n")

    Thalia.Libraries.subscribe_scans()

    {:ok, library} =
      Thalia.Libraries.create_library(scope, %{
        "name" => "Movies",
        "type" => "movies",
        "roots" => [dir]
      })

    scan!(scope, library.id)

    assert [%{language: "eng", forced: false}, %{language: "fre", forced: true}] =
             Repo.all(from s in SubtitleFile, order_by: s.language)

    File.rm!(french)
    scan!(scope, library.id)

    assert [%{path: ^english}] = Repo.all(SubtitleFile)
  end

  # Scans run in the app-wide scanner: wait for it, so its writes end inside this test.
  defp scan!(scope, library_id) do
    {:ok, _scan} = Thalia.Libraries.start_scan(scope, library_id)
    assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 10_000
  end
end

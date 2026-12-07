defmodule Thalia.DownloadsTest do
  @moduledoc """
  Downloads made for real with the pinned ffmpeg: a movie into an MP4 (scaled and encoded,
  or copied), an audiobook's parts into one M4B with chapters and cover. Not async: scans and
  the probe read files from other processes.
  """
  use Thalia.DataCase

  import Thalia.AccountsFixtures
  import Thalia.AudiobookFixtures

  alias Thalia.Accounts.Scope
  alias Thalia.Downloads
  alias Thalia.Downloads.{Download, Worker}
  alias Thalia.Media.Item
  alias Thalia.Repo

  @moduletag :tmp_dir

  # A 720p H.264 movie with stereo AAC, an English SRT subtitle and two chapters, scanned.
  defp movie_fixture(dir) do
    movie = Path.join(dir, "Clip (2020)/Clip (2020).mkv")
    File.mkdir_p!(Path.dirname(movie))
    srt = Path.join(dir, "subs.srt")

    File.write!(
      srt,
      "1\n00:00:00,500 --> 00:00:02,000\nHello\n\n2\n00:00:02,500 --> 00:00:03,500\nThere\n"
    )

    meta = Path.join(dir, "chapters.txt")

    File.write!(meta, """
    ;FFMETADATA1
    [CHAPTER]
    TIMEBASE=1/1000
    START=0
    END=2000
    title=Opening
    [CHAPTER]
    TIMEBASE=1/1000
    START=2000
    END=4000
    title=Closing
    """)

    {:ok, _} =
      Thalia.FFmpeg.run(
        ~w(-hide_banner -loglevel error -y
           -f lavfi -i testsrc2=size=1280x720:rate=24:duration=4
           -f lavfi -i sine=frequency=440:sample_rate=48000:duration=4) ++
          ["-i", srt, "-i", meta] ++
          ~w(-map 0:v -map 1:a -map 2:s -map_chapters 3
             -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac -ac 2 -c:s srt
             -metadata:s:s:0 language=eng -metadata:s:a:0 language=eng) ++ [movie],
        60_000,
        nil,
        fn _line, acc -> acc end
      )

    admin = admin_fixture()
    scope = Scope.for_user(admin)
    Thalia.Libraries.subscribe_scans()

    {:ok, library} =
      Thalia.Libraries.create_library(scope, %{
        "name" => "Movies",
        "type" => "movies",
        "roots" => [dir]
      })

    {:ok, _scan} = Thalia.Libraries.start_scan(scope, library.id)
    library_id = library.id
    assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 20_000
    {scope, Repo.get_by!(Item, type: :movie)}
  end

  defp probe!(path) do
    {:ok, result} = Thalia.Probe.probe(path)
    result
  end

  describe "a movie" do
    test "is scaled down and encoded to fit the profile, keeping subtitles and chapters",
         %{tmp_dir: dir} do
      {scope, movie} = movie_fixture(dir)
      Downloads.subscribe(scope)

      assert {:ok, %Download{status: :queued, profile: :low} = download} =
               Downloads.request_download(scope, movie.id, "low")

      assert download.title == "Clip"
      assert download.type == :movie
      id = download.id
      assert_receive {:download, %Download{id: ^id, status: :queued}}

      assert %Download{status: :ready} = ready = Worker.make(id)
      assert_receive {:download, %Download{id: ^id, status: :running}}
      assert_receive {:download, %Download{id: ^id, status: :ready, url: url}}
      assert url == "/api/v1/downloads/#{id}/file"
      assert ready.size_bytes == File.stat!(ready.path).size
      assert Path.extname(ready.path) == ".mp4"
      refute File.exists?(Downloads.work_dir(id))

      result = probe!(ready.path)
      assert result.container =~ "mp4"
      assert_in_delta result.duration_ms, 4000, 200
      video = Enum.find(result.streams, &(&1.type == :video))
      assert {video.codec, video.height} == {"h264", 480}
      assert video.width in 850..854
      assert %{codec: "aac", channels: 2} = Enum.find(result.streams, &(&1.type == :audio))

      assert %{codec: "mov_text", language: "eng"} =
               Enum.find(result.streams, &(&1.type == :subtitle))

      assert Enum.map(result.chapters, & &1.title) == ["Opening", "Closing"]
      assert result.tags["title"] == "Clip"
    end

    test "already inside the profile is copied", %{tmp_dir: dir} do
      {scope, movie} = movie_fixture(dir)
      {:ok, download} = Downloads.request_download(scope, movie.id, :high)
      assert %Download{status: :ready, path: path} = Worker.make(download.id)

      video = Enum.find(probe!(path).streams, &(&1.type == :video))
      assert {video.codec, video.width, video.height} == {"h264", 1280, 720}
    end

    test "asked for again is the same download; a failed one is retried", %{tmp_dir: dir} do
      {scope, movie} = movie_fixture(dir)
      {:ok, first} = Downloads.request_download(scope, movie.id, :medium)
      assert {:ok, %Download{id: id}} = Downloads.request_download(scope, movie.id, "medium")
      assert id == first.id

      # Another size or audio track is another download.
      {:ok, other} = Downloads.request_download(scope, movie.id, :low)
      assert other.id != first.id
      {:ok, track} = Downloads.request_download(scope, movie.id, :medium, audio_stream: 1)
      assert track.id != first.id

      Repo.update_all(from(d in Download, where: d.id == ^id), set: [status: :failed, error: "x"])

      assert {:ok, %Download{id: ^id, status: :queued, error: nil}} =
               Downloads.request_download(scope, movie.id, :medium)

      assert [_, _, _] = Downloads.list_downloads(scope)
      assert [_, _, _] = Downloads.list_downloads(scope, item_id: movie.id)
    end

    test "is the user's own; deleting removes its file", %{tmp_dir: dir} do
      {scope, movie} = movie_fixture(dir)
      {:ok, download} = Downloads.request_download(scope, movie.id, :low)
      %Download{path: path} = Worker.make(download.id)
      assert {:ok, _download, ^path} = Downloads.file(scope, download.id)

      someone = Scope.for_user(user_fixture())
      assert Downloads.get_download(someone, download.id) == nil
      assert Downloads.list_downloads(someone) == []
      assert Downloads.delete_download(someone, download.id) == {:error, :not_found}

      Downloads.subscribe(scope)
      assert Downloads.delete_download(scope, download.id) == :ok
      refute File.exists?(path)
      id = download.id
      assert_receive {:download_deleted, ^id}
      assert Downloads.get_download(scope, download.id) == nil
    end

    test "an audio track it doesn't have fails, with the reason", %{tmp_dir: dir} do
      {scope, movie} = movie_fixture(dir)
      {:ok, download} = Downloads.request_download(scope, movie.id, :low, audio_stream: 9)
      assert %Download{status: :failed, error: error} = Worker.make(download.id)
      assert error =~ "gone"
    end
  end

  test "asking for a show downloads its episodes, or the unwatched ones", %{tmp_dir: dir} do
    library =
      Thalia.MediaFixtures.library_fixture(:shows, dir, [
        "Show/Season 1/Show - S01E01.mkv",
        "Show/Season 1/Show - S01E02.mkv"
      ])

    scope = Scope.for_user(admin_fixture())
    show = Repo.get_by!(Item, type: :show, library_id: library.id)

    [first, second] =
      Repo.all(from i in Item, where: i.type == :episode, order_by: i.episode_number)

    {:ok, _} = Thalia.Media.set_watched(scope, first.id, true)

    assert {:ok, [only]} = Downloads.request_downloads(scope, show.id, :low, unplayed_only: true)
    assert only.item_id == second.id
    assert only.show_title == "Show"
    assert {only.season_number, only.episode_number} == {1, 2}

    assert {:ok, [a, b]} = Downloads.request_downloads(scope, show.id, :low)
    assert {a.item_id, b.item_id} == {first.id, second.id}
    assert b.id == only.id
    assert [_, _] = Downloads.list_downloads(scope, item_id: show.id)
  end

  test "a profile that doesn't exist is refused" do
    scope = Scope.for_user(user_fixture())
    assert {:error, {:invalid, message}} = Downloads.request_download(scope, 1, "huge")
    assert message =~ "high, medium, low"
    assert Downloads.request_download(scope, 999_999, :low) == {:error, :not_found}
  end

  describe "an audiobook" do
    test "of several parts is joined into one M4B with chapters and cover" do
      audiobook_library_fixture()
      scope = Scope.for_user(admin_fixture())
      book = Repo.get_by!(Item, type: :audiobook, title: "The First Book")

      {:ok, download} = Downloads.request_download(scope, book.id, :medium)
      assert download.type == :audiobook

      assert %Download{status: :ready, path: path, duration_ms: duration} =
               Worker.make(download.id)

      assert Path.extname(path) == ".m4b"
      assert_in_delta duration, 5000, 200

      result = probe!(path)
      assert_in_delta result.duration_ms, 5000, 300
      assert [%{codec: "aac"}] = Enum.filter(result.streams, &(&1.type == :audio))
      assert [%{attached_pic: true}] = Enum.filter(result.streams, &(&1.type == :video))
      %{chapters: chapters} = Thalia.Media.get_book(scope, book.id)
      assert length(result.chapters) == length(chapters)
      assert List.last(result.chapters).title == "The Ending"
      assert result.tags["artist"] == "Ann Author"
      assert result.tags["album"] == "The First Book"
    end

    test "that is one AAC file within the profile is copied, chapters and all" do
      audiobook_library_fixture()
      scope = Scope.for_user(admin_fixture())
      book = Repo.get_by!(Item, type: :audiobook, title: "Second")

      {:ok, download} = Downloads.request_download(scope, book.id, :high)
      assert %Download{status: :ready, path: path} = Worker.make(download.id)

      result = probe!(path)
      assert Enum.map(result.chapters, & &1.title) == ["Start", "Finish"]
      assert [%{codec: "aac"}] = Enum.filter(result.streams, &(&1.type == :audio))
    end
  end
end

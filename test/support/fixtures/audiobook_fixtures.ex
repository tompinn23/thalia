defmodule Thalia.AudiobookFixtures do
  @moduledoc """
  A small audiobook library on disk, made with the pinned ffmpeg and scanned for real
  (`Thalia.Scanner.Run`), so tests see what probing, organizing and metadata make of it:

      Ann Author/The First Book/01.mp3   3 s, tagged: album, artist, narrator (composer),
                                         track 1/2, comment (the description), genre
      Ann Author/The First Book/02.mp3   2 s, track 2/2, title "The Ending"
      Ann Author/The First Book/cover.jpg
      Ann Author/Second.m4b              4 s, two chapters ("Start", "Finish"), cover art inside

  Tests that use it can't be async: the scan reads files from other processes.
  """

  alias Thalia.Libraries.Scan
  alias Thalia.Media.{Library, LibraryRoot}
  alias Thalia.Repo

  @doc "Makes the library's files under a new folder and scans it. Returns the library."
  def audiobook_library_fixture do
    root =
      Path.join([
        Application.fetch_env!(:thalia, :data_dir),
        "audiobooks-#{System.unique_integer([:positive])}"
      ])

    File.rm_rf!(root)
    write_books!(root)
    ExUnit.Callbacks.on_exit(fn -> File.rm_rf!(root) end)

    library =
      Repo.insert!(%Library{
        name: "Audiobooks",
        type: :audiobooks,
        roots: [%LibraryRoot{path: root}]
      })

    scan =
      Repo.insert!(%Scan{library_id: library.id, status: :running, queued_at: DateTime.utc_now()})

    {:ok, _scan} = Thalia.Scanner.Run.run(scan)
    library
  end

  defp write_books!(root) do
    book = Path.join([root, "Ann Author", "The First Book"])
    File.mkdir_p!(book)

    ffmpeg!(
      ~w(-f lavfi -i sine=frequency=440:duration=3 -c:a libmp3lame -b:a 32k) ++
        meta(
          album: "The First Book",
          artist: "Ann Author",
          composer: "Ned Narrator",
          track: "1/2",
          genre: "Fantasy; Adventure",
          comment: "A book about the beginning.",
          title: "The Beginning"
        ) ++ [Path.join(book, "01.mp3")]
    )

    ffmpeg!(
      ~w(-f lavfi -i sine=frequency=660:duration=2 -c:a libmp3lame -b:a 32k) ++
        meta(album: "The First Book", artist: "Ann Author", track: "2/2", title: "The Ending") ++
        [Path.join(book, "02.mp3")]
    )

    ffmpeg!(~w(-f lavfi -i color=c=navy:s=64x64 -frames:v 1) ++ [Path.join(book, "cover.jpg")])

    chapters = Path.join(root, "chapters.txt")

    File.write!(chapters, """
    ;FFMETADATA1
    title=Second
    artist=Ann Author

    [CHAPTER]
    TIMEBASE=1/1000
    START=0
    END=2000
    title=Start

    [CHAPTER]
    TIMEBASE=1/1000
    START=2000
    END=4000
    title=Finish
    """)

    art = Path.join(root, "art.jpg")
    ffmpeg!(~w(-f lavfi -i color=c=red:s=64x64 -frames:v 1) ++ [art])

    ffmpeg!(
      ~w(-f lavfi -i sine=frequency=550:duration=4 -i) ++
        [art, "-i", chapters] ++
        ~w(-map 0:a -map 1:v -map_metadata 2 -map_chapters 2 -c:a aac -b:a 32k
           -c:v copy -disposition:v attached_pic -f mp4) ++
        [Path.join([root, "Ann Author", "Second.m4b"])]
    )

    File.rm!(chapters)
    File.rm!(art)
  end

  defp meta(tags), do: Enum.flat_map(tags, fn {k, v} -> ["-metadata", "#{k}=#{v}"] end)

  defp ffmpeg!(args) do
    case Thalia.FFmpeg.run(~w(-nostdin -v error -y) ++ args, 30_000, nil, fn _, acc -> acc end) do
      {:ok, _} -> :ok
      {:error, message} -> raise "ffmpeg #{Enum.join(args, " ")}: #{message}"
    end
  end
end

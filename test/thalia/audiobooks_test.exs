defmodule Thalia.AudiobooksTest do
  use ExUnit.Case, async: true

  alias Thalia.Audiobooks
  alias Thalia.Media.{Chapter, MediaFile}

  defp file(id, path, duration_ms, opts \\ []) do
    %MediaFile{
      id: id,
      path: path,
      duration_ms: duration_ms,
      tags: Keyword.get(opts, :tags, %{}),
      chapters: Keyword.get(opts, :chapters, []),
      streams: []
    }
  end

  test "parts play in disc, track, then natural path order" do
    files = [
      file(1, "/b/Part 10.mp3", 1),
      file(2, "/b/Part 2.mp3", 1),
      file(3, "/b/CD 2/01.mp3", 1),
      file(4, "/b/x.mp3", 1, tags: %{"track" => "1/3", "disc" => "1"}),
      file(5, "/b/CD 1/01.mp3", 1)
    ]

    assert files |> Audiobooks.order() |> Enum.map(& &1.id) == [2, 1, 5, 4, 3]
  end

  test "parts start where the one before ends; chapters run on the book's timeline" do
    parts =
      Audiobooks.parts([
        file(1, "/b/01 Opening.mp3", 60_000, tags: %{"title" => "Opening", "track" => "1"}),
        file(2, "/b/02.m4b", 120_000,
          tags: %{"track" => "2"},
          chapters: [
            %Chapter{start_ms: 0, end_ms: 50_000, title: "One"},
            %Chapter{start_ms: 50_000, end_ms: 999_000, title: nil}
          ]
        )
      ])

    assert [%{start_ms: 0, title: "Opening"}, %{start_ms: 60_000, duration_ms: 120_000}] = parts

    assert [
             %{index: 0, title: "Opening", start_ms: 0, end_ms: 60_000, part: 0},
             %{index: 1, title: "One", start_ms: 60_000, end_ms: 110_000, part: 1},
             %{index: 2, title: "Chapter 2", start_ms: 110_000, end_ms: 180_000, part: 1}
           ] = Audiobooks.chapters(parts)

    assert {%{index: 1}, 15_000} = Audiobooks.locate(parts, 75_000)
    assert {%{index: 0}, 0} = Audiobooks.locate(parts, 0)
    assert {%{index: 1}, 120_000} = Audiobooks.locate(parts, 10_000_000)
  end
end

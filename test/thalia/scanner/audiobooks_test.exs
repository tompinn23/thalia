defmodule Thalia.Scanner.AudiobooksTest do
  use ExUnit.Case, async: true

  alias Thalia.Scanner.{Audiobooks, Organize}

  @library %{type: :audiobooks, roots: [%{path: "/books"}]}
  @no_templates %{
    show_folder: nil,
    season_folder: nil,
    episode: nil,
    movie_folder: nil,
    movie_file: nil
  }

  # {path, tags} pairs, numbered from 1 in order.
  defp plan(files) do
    files =
      files
      |> Enum.with_index(1)
      |> Enum.map(fn
        {{path, tags}, id} -> %{id: id, path: path, tags: tags}
        {path, id} -> %{id: id, path: path, tags: %{}}
      end)

    Organize.plan(@library, files, @no_templates)
  end

  # Each book's node by title, with its file ids sorted.
  defp books(plan) do
    files = Enum.group_by(plan.links, &elem(&1, 1), &elem(&1, 0))

    Map.new(plan.nodes, fn {key, node} ->
      {node.title, Map.put(node, :files, Enum.sort(files[key]))}
    end)
  end

  test "a folder of parts is one book, named by its folders" do
    books =
      plan([
        "/books/Ursula K. Le Guin/A Wizard of Earthsea/01.mp3",
        "/books/Ursula K. Le Guin/A Wizard of Earthsea/02.mp3",
        "/books/Ursula K. Le Guin/A Wizard of Earthsea/cover.mp3"
      ])
      |> books()

    assert %{
             "A Wizard of Earthsea" => %{
               type: :audiobook,
               author: "Ursula K. Le Guin",
               series: nil,
               files: [1, 2, 3],
               key: "audiobook:ursulakleguin:awizardofearthsea"
             }
           } = books
  end

  test "disc folders belong to their book" do
    books =
      plan([
        "/books/Frank Herbert/Dune/CD 1/01.mp3",
        "/books/Frank Herbert/Dune/CD 1/02.mp3",
        "/books/Frank Herbert/Dune/CD 2/01.mp3"
      ])
      |> books()

    assert %{"Dune" => %{author: "Frank Herbert", files: [1, 2, 3]}} = books
    assert map_size(books) == 1
  end

  test "author, series, position, year and narrator from the folders" do
    books =
      plan([
        "/books/J.R.R. Tolkien/The Lord of the Rings/Book 2 - The Two Towers {Rob Inglis}/a.mp3",
        "/books/J.R.R. Tolkien/The Lord of the Rings/1954 - The Fellowship of the Ring/a.mp3"
      ])
      |> books()

    assert %{
             "The Two Towers" => %{
               author: "J.R.R. Tolkien",
               series: "The Lord of the Rings",
               series_position: 2.0,
               narrator: "Rob Inglis"
             },
             "The Fellowship of the Ring" => %{year: 1954, series_position: nil}
           } = books
  end

  test "single-file books side by side in an author folder are books of their own" do
    books =
      plan([
        "/books/Iain M. Banks/Consider Phlebas.m4b",
        "/books/Iain M. Banks/The Player of Games.m4b",
        "/books/Loose.mp3",
        "/books/Also Loose (1999).mp3"
      ])
      |> books()

    assert %{
             "Consider Phlebas" => %{author: "Iain M. Banks", files: [1]},
             "The Player of Games" => %{author: "Iain M. Banks", files: [2]},
             "Loose" => %{author: nil, files: [3]},
             "Also Loose" => %{year: 1999, files: [4]}
           } = books
  end

  test "tags win over folder names, and albums split a folder" do
    books =
      plan([
        {"/books/Misc/a1.mp3",
         %{
           "album" => "Hyperion (Disc 1)",
           "artist" => "Dan Simmons",
           "composer" => "Marc Vietor",
           "date" => "1989-05-26",
           "series" => "Hyperion Cantos",
           "series-part" => "1"
         }},
        {"/books/Misc/a2.mp3", %{"album" => "Hyperion (Disc 2)", "artist" => "Dan Simmons"}},
        {"/books/Misc/b.mp3", %{"album" => "Endymion", "album_artist" => "Dan Simmons"}},
        {"/books/Single.m4b", %{"title" => "The Left Hand of Darkness"}}
      ])
      |> books()

    assert %{
             "Hyperion" => %{
               author: "Dan Simmons",
               narrator: "Marc Vietor",
               year: 1989,
               series: "Hyperion Cantos",
               series_position: 1.0,
               files: [1, 2]
             },
             "Endymion" => %{author: "Dan Simmons", series: nil, files: [3]},
             "The Left Hand of Darkness" => %{files: [4]}
           } = books
  end

  test "files outside the roots are unmatched; placed ones counted" do
    plan = plan(["/books/A/B/1.mp3", "/elsewhere/x.mp3"])
    assert plan.unmatched == 1
    assert plan.by_fallback == 1
    assert map_size(plan.nodes) == 1
  end

  describe "parse_name/1" do
    test "reads positions, years and narrators" do
      assert %{title: "Title", position: 3.0} = Audiobooks.parse_name("03. Title")
      assert %{title: "Title", position: 1.5} = Audiobooks.parse_name("Vol 1.5 - Title")
      assert %{title: "Saga", position: 4.0} = Audiobooks.parse_name("Saga, Book 4")
      assert %{title: "Dune", year: 1965} = Audiobooks.parse_name("Dune (1965)")
      assert %{title: "11.22.63", position: nil} = Audiobooks.parse_name("11.22.63")
      assert %{title: "50 Shades", position: nil} = Audiobooks.parse_name("50 Shades")
      assert %{title: "1984", year: nil} = Audiobooks.parse_name("1984")
    end
  end
end

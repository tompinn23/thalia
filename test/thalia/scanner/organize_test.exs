defmodule Thalia.Scanner.OrganizeTest do
  use ExUnit.Case, async: true

  alias Thalia.Scanner.{NamingTemplate, Organize}

  @no_templates %{
    show_folder: nil,
    season_folder: nil,
    episode: nil,
    movie_folder: nil,
    movie_file: nil
  }

  defp files(paths),
    do: paths |> Enum.with_index(1) |> Enum.map(fn {path, id} -> %{id: id, path: path} end)

  defp titles(plan), do: Map.new(plan.nodes, fn {key, node} -> {key, node.title} end)

  defp compile!(source) do
    {:ok, template} = NamingTemplate.compile(source)
    template
  end

  describe "movies" do
    @movies %{type: :movies, roots: [%{path: "E:/Movies"}, %{path: "E:/Movies/Kids"}]}

    test "places movies by folder or file name and skips extras, samples and strays" do
      templates = %{
        @no_templates
        | movie_folder: compile!("{Movie CleanTitle} ({Release Year}) {tmdb-{TmdbId}}")
      }

      plan =
        Organize.plan(
          @movies,
          files([
            "E:/Movies/Alien (1979) {tmdb-348}/Alien.mkv",
            "E:/Movies/Alien (1979) {tmdb-348}/Alien.Directors.Cut.mkv",
            "E:/Movies/Alien (1979) {tmdb-348}/Extras/Making of.mkv",
            "E:/Movies/Sci-Fi/Blade Runner (1982).mkv",
            "E:/Movies/Kids/Up (2009)/Up-sample.mkv",
            "E:/Movies/Kids/Up (2009)/Up.mkv",
            "E:/Movies/(2001)/(2001).mkv",
            "D:/Elsewhere/x.mkv"
          ]),
          templates
        )

      assert titles(plan) == %{
               "movie:tmdb:348" => "Alien",
               "movie:bladerunner:1982" => "Blade Runner",
               "movie:up:2009" => "Up"
             }

      assert Enum.sort(plan.links) == [
               {1, "movie:tmdb:348"},
               {2, "movie:tmdb:348"},
               {4, "movie:bladerunner:1982"},
               {6, "movie:up:2009"}
             ]

      assert %{by_template: 2, by_fallback: 2, skipped: 2, unmatched: 2} = plan
      assert length(plan.examples) == 2
    end

    test "merges ids from the folder and the file" do
      plan =
        Organize.plan(
          @movies,
          files(["E:/Movies/Alien (1979) {tmdb-348}/Alien {imdb-tt0078748}.mkv"]),
          @no_templates
        )

      assert %{"movie:imdb:tt0078748" => %{imdb_id: "tt0078748", tmdb_id: "348", year: 1979}} =
               plan.nodes
    end
  end

  describe "shows" do
    @shows %{type: :shows, roots: [%{path: "E:/TV"}]}

    test "builds the show, season and episode tree" do
      templates = %{
        @no_templates
        | episode:
            compile!(
              "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle} [{Quality Full}]"
            )
      }

      plan =
        Organize.plan(
          @shows,
          files([
            "E:/TV/Peacemaker (2022) {imdb-tt13146488}/Season 01/Peacemaker (2022) - S01E04 - The Choad Less Traveled [Bluray-1080p].mkv",
            "E:/TV/Firefly/Specials/Firefly.S00E01.Serenity.Pilot.720p.mkv"
          ]),
          templates
        )

      show = "show:imdb:tt13146488"

      assert %{
               ^show => %{type: :show, title: "Peacemaker", year: 2022, parent_key: nil},
               "show:imdb:tt13146488/season:1" => %{type: :season, parent_key: ^show},
               "show:imdb:tt13146488/episode:1:4" => %{
                 type: :episode,
                 title: "The Choad Less Traveled",
                 parent_key: "show:imdb:tt13146488/season:1",
                 season_number: 1,
                 episode_number: 4
               },
               "show:firefly:/season:0" => %{title: "Specials", season_number: 0}
             } = plan.nodes

      assert %{by_template: 1, by_fallback: 1} = plan
    end

    test "a real episode title replaces a placeholder but not the other way round" do
      plan =
        Organize.plan(
          @shows,
          files([
            "E:/TV/Firefly/Season 01/Firefly - S01E01-E02 - Serenity.mkv",
            "E:/TV/Firefly/Season 01/Firefly - S01E01 - Serenity Part 1.mkv",
            "E:/TV/Firefly/Season 01/Firefly - S01E03 - The Train Job.mkv",
            "E:/TV/Firefly/Season 01/Firefly - S01E03.mkv",
            "E:/TV/Firefly/Extras/Gag Reel.mkv",
            "E:/TV/Firefly/notes.mkv"
          ]),
          @no_templates
        )

      assert titles(plan) == %{
               "show:firefly:" => "Firefly",
               "show:firefly:/season:1" => "Season 1",
               "show:firefly:/episode:1:1" => "Serenity Part 1",
               "show:firefly:/episode:1:2" => "Episode 2",
               "show:firefly:/episode:1:3" => "The Train Job"
             }

      assert Enum.sort(plan.links) == [
               {1, "show:firefly:/episode:1:1"},
               {1, "show:firefly:/episode:1:2"},
               {2, "show:firefly:/episode:1:1"},
               {3, "show:firefly:/episode:1:3"},
               {4, "show:firefly:/episode:1:3"}
             ]

      assert %{skipped: 1, unmatched: 1} = plan
    end

    test "rejects files without a show name or episode number" do
      plan =
        Organize.plan(
          @shows,
          files(["E:/TV/(2005)/Season 01/S01E01.mkv", "E:/TV/Firefly/Serenity.mkv"]),
          @no_templates
        )

      assert plan.nodes == %{}
      assert %{unmatched: 2} = plan
    end
  end

  test "keeps at most 50 unmatched examples" do
    paths = for n <- 1..60, do: "D:/Elsewhere/#{n}.mkv"

    plan =
      Organize.plan(%{type: :movies, roots: [%{path: "E:/Movies"}]}, files(paths), @no_templates)

    assert plan.unmatched == 60
    assert length(plan.examples) == 50
  end

  test "keys by external id when there is one, else by title and year" do
    assert Organize.key(:show, %{
             name: "Doctor Who",
             year: 2005,
             ids: %{"tvdb" => "78804", "imdb" => "TT0436992"}
           }) ==
             "show:imdb:tt0436992"

    assert Organize.key(:movie, %{name: "The Amélie Show (US)", year: 2001, ids: %{}}) ==
             "movie:theamelieshowus:2001"

    assert Organize.key(:show, %{name: "Firefly", year: nil, ids: %{}}) == "show:firefly:"
  end
end

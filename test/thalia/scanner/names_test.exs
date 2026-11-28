defmodule Thalia.Scanner.NamesTest do
  # Most cases are real names from a Sonarr-managed library.
  use ExUnit.Case, async: true

  alias Thalia.Scanner.Names

  test "parses show folders" do
    assert Names.parse_name("Peacemaker (2022) {imdb-tt13146488}") ==
             %{name: "Peacemaker", year: 2022, ids: %{"imdb" => "tt13146488"}}

    assert Names.parse_name("Ghosts (US) (2021) {imdb-tt11379026}") ==
             %{name: "Ghosts (US)", year: 2021, ids: %{"imdb" => "tt11379026"}}

    assert Names.parse_name("The Office (US) (2005)") ==
             %{name: "The Office (US)", year: 2005, ids: %{}}

    assert Names.parse_name("Mr. Robot (2015) [tvdbid-289590] [imdbid-tt4158110]") ==
             %{name: "Mr. Robot", year: 2015, ids: %{"tvdb" => "289590", "imdb" => "tt4158110"}}

    assert Names.parse_name("Firefly") == %{name: "Firefly", year: nil, ids: %{}}
  end

  test "parses movie names" do
    assert Names.parse_name("Alien (1979) {tmdb-348}") ==
             %{name: "Alien", year: 1979, ids: %{"tmdb" => "348"}}

    for {name, title, year} <- [
          {"Alien (1979) [Bluray-1080p][DTS 5.1][x264]", "Alien", 1979},
          {"Blade Runner 2049 (2017)", "Blade Runner 2049", 2017},
          {"Blade.Runner.2049.2017.1080p.BluRay.x264-GRP", "Blade Runner 2049", 2017},
          {"2001.A.Space.Odyssey.1968.2160p.UHD.BluRay", "2001 A Space Odyssey", 1968},
          {"1917 (2019)", "1917", 2019},
          {"Charlotte's Web (1973)", "Charlotte's Web", 1973}
        ] do
      assert Names.parse_name(name) == %{name: title, year: year, ids: %{}}, name
    end
  end

  test "parses season folders" do
    assert Names.parse_season_folder("Season 1") == 1
    assert Names.parse_season_folder("Season 12") == 12
    assert Names.parse_season_folder("S02") == 2
    assert Names.parse_season_folder("Specials") == 0
    assert Names.parse_season_folder("Extras") == nil
  end

  test "parses Sonarr episodes" do
    assert_episode(
      1,
      [4],
      "The Choad Less Traveled",
      "Peacemaker (2022) - S01E04 - The Choad Less Traveled [Bluray-1080p][DTS-HD MA 5.1][x264]"
    )

    assert_episode(
      0,
      [3],
      "Fantasy High LIVE in Brooklyn",
      "Dimension 20 (2018) - S00E03 - Fantasy High LIVE in Brooklyn [WEBDL-1080p][AAC 2.0][x264]"
    )

    assert_episode(
      4,
      [8],
      "The Vat of Acid Episode",
      "Rick and Morty (2013) - S04E08 - The Vat of Acid Episode [WEBDL-1080p][EAC3 2.0][x264]"
    )

    assert_episode(1, [1], nil, "Show - S01E01 [WEBDL-1080p]")
  end

  test "parses multi-episode files" do
    assert_episode(
      3,
      [5, 6],
      "Too Young and The Monster",
      "Adventure Time (2010) - S03E05-E06 - Too Young and The Monster [WEBDL-720p][AAC 2.0][h264]"
    )

    assert_episode(
      8,
      [1, 2, 3],
      "Back in the Red",
      "Red Dwarf (1988) - S08E01-E03 - Back in the Red [Bluray-1080p][DTS 2.0][x264]"
    )

    assert_episode(
      7,
      Enum.to_list(12..26),
      "31st Century Fox...Meanwhile",
      "Futurama (1999) - S07E12-E26 - 31st Century Fox...Meanwhile [Bluray-1080p][DTS 5.1][x264]"
    )

    assert_episode(1, [1, 2], nil, "Show.S01E01E02.720p.HDTV")
    assert_episode(1, [1, 2, 3], nil, "Show S01E01-02-03 [HDTV]")
    assert_episode(1, [1, 2, 3], nil, "Show S01E01-03 [HDTV]")
  end

  test "parses old-style numbering" do
    assert_episode(3, [8], "Human Nature (1)", "s03x08-Human Nature (1)-Bluray-1080p.x264.DTS")
    assert_episode(7, [14], "2-D Blacktop", "s07x14-2-D Blacktop-Bluray-1080p.x264.DTS")

    assert_episode(
      7,
      [16],
      "T. - The Terrestrial",
      "s07x16-T. - The Terrestrial-Bluray-1080p.x264.DTS"
    )

    assert_episode(
      7,
      [15],
      "The Burning Beekeeper",
      "s07x15-The Burning Beekeeper-WEBRip-1080p.x264.EAC3"
    )

    assert_episode(2, [3], nil, "Show 2x03")

    # A title starting with a number is not a range to it.
    assert_episode(4, [4], "404 Not Found", "s04x04-404 Not Found-Bluray-1080p.AVC.DTS-HD.MA")

    assert_episode(
      4,
      [4],
      "404 Not Found",
      "Mr. Robot (2015) - S04E04-404 Not Found [Bluray-1080p]"
    )

    assert_episode(1, [3, 4], "Two Parter", "Show - S01E03-04 - Two Parter")
  end

  # Dots in a spaced name are part of the title; only whole scene names are de-dotted.
  test "keeps dots in titles" do
    assert_episode(
      1,
      [8],
      "L.O.D.R.S.V.P",
      "Archer (2009) - S01E08 - L.O.D.R.S.V.P [WEBDL-1080p][AAC 2.0][x264]"
    )

    assert_episode(
      1,
      [1],
      "eps1.0_hellofriend.mov",
      "Mr. Robot (2015) - S01E01 - eps1.0_hellofriend.mov [Bluray-1080p][DTS 5.1][x264]"
    )

    assert_episode(
      7,
      [9],
      "WUPHF.com",
      "The Office (US) (2005) - S07E09 - WUPHF.com [WEBDL-1080p][EAC3 5.1][x264]"
    )

    assert Names.parse_name("The Venture Bros. (2004) {imdb-tt0417373}") ==
             %{name: "The Venture Bros.", year: 2004, ids: %{"imdb" => "tt0417373"}}

    assert Names.parse_name("Mr. Robot (2015)") == %{name: "Mr. Robot", year: 2015, ids: %{}}
  end

  test "parses scene names" do
    assert_episode(1, [1], "Pilot", "The.Office.US.S01E01.Pilot.720p.WEB-DL.DD5.1.H.264-GRP")
    assert_episode(5, [14], nil, "show.name.s05e14.1080p.web.h264-grp")
  end

  test "does not mistake resolutions or codecs for episodes" do
    assert Names.parse_episode("Some Movie (2010) [Bluray-1920x1080][x264]") == nil
    assert Names.parse_episode("Movie.2010.1080p.x264") == nil
    assert %{episodes: [2]} = Names.parse_episode("Show S01E02-1080p")
  end

  test "recognises extras and samples" do
    assert Names.extras_dir?("Featurettes")
    assert Names.extras_dir?("Behind The Scenes")
    refute Names.extras_dir?("Specials")
    assert Names.sample?("movie-sample")
    assert Names.sample?("Sample")
    refute Names.sample?("Samples of Life (2020)")
  end

  test "returns text before the marker" do
    assert %{before: "Firefly - "} = Names.parse_episode("Firefly - S01E02 - The Train Job")
    assert %{title: nil} = Names.parse_episode("Firefly S01E02")
  end

  defp assert_episode(season, episodes, title, file_name) do
    assert %{season: ^season, episodes: ^episodes, title: ^title} =
             Names.parse_episode(file_name)
  end
end

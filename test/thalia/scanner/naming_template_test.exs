defmodule Thalia.Scanner.NamingTemplateTest do
  use ExUnit.Case, async: true

  alias Thalia.Scanner.NamingTemplate

  # Sonarr's standard episode format with media info, as used on a real library.
  @sonarr_episode "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle} " <>
                    "[{Quality Full}]{[MediaInfo AudioCodec}{ MediaInfo AudioChannels]}" <>
                    "{[MediaInfo VideoCodec]}{-Release Group}"

  defp compile!(source) do
    {:ok, template} = NamingTemplate.compile(source)
    template
  end

  test "reads Sonarr episode names" do
    assert NamingTemplate.match(
             compile!(@sonarr_episode),
             "Peacemaker (2022) - S01E04 - The Choad Less Traveled [Bluray-1080p][DTS-HD MA 5.1][x264]"
           ) == %{
             title: "Peacemaker",
             year: 2022,
             ids: %{},
             season: 1,
             episodes: [4],
             episode_title: "The Choad Less Traveled"
           }
  end

  test "reads multi-episode ranges" do
    match =
      NamingTemplate.match(
        compile!(@sonarr_episode),
        "Adventure Time (2010) - S03E05-E06 - Too Young and The Monster [WEBDL-720p][AAC 2.0][h264]"
      )

    assert match.episodes == [5, 6]
    assert match.episode_title == "Too Young and The Monster"
  end

  test "keeps dots and parens in titles" do
    template = compile!(@sonarr_episode)

    assert NamingTemplate.match(
             template,
             "Archer (2009) - S01E08 - L.O.D.R.S.V.P [WEBDL-1080p][AAC 2.0][x264]"
           ).episode_title == "L.O.D.R.S.V.P"

    assert NamingTemplate.match(
             template,
             "Ghosts (US) (2021) - S05E21-E22 - Up the Creek and Across the Pond [HDTV-720p][AAC 2.0][x264]"
           ).title == "Ghosts (US)"
  end

  test "reads id idioms" do
    plex =
      NamingTemplate.match(
        compile!("{Series TitleYear} {imdb-{ImdbId}}"),
        "Doctor Who (2005) {imdb-tt0436992}"
      )

    assert {plex.title, plex.year, plex.ids} == {"Doctor Who", 2005, %{"imdb" => "tt0436992"}}

    jellyfin =
      NamingTemplate.match(
        compile!("{Movie CleanTitle} ({Release Year}) [tmdbid-{TmdbId}]"),
        "Alien (1979) [tmdbid-348]"
      )

    assert {jellyfin.title, jellyfin.year, jellyfin.ids} == {"Alien", 1979, %{"tmdb" => "348"}}
  end

  test "reads season folders" do
    template = compile!("Season {season:00}")

    assert NamingTemplate.match(template, "Season 03").season == 3
    assert NamingTemplate.match(template, "Season 3").season == 3
    assert NamingTemplate.match(template, "Specials") == nil
  end

  test "optional tokens may be missing" do
    template =
      compile!("{Movie Title} ({Release Year}) {Edition Tags} {[Quality Full]}{-Release Group}")

    assert NamingTemplate.match(template, "Blade Runner (1982) Final Cut [Bluray-2160p]-GRP").title ==
             "Blade Runner"

    assert NamingTemplate.match(template, "Blade Runner (1982)").title == "Blade Runner"
  end

  test "does not match other naming schemes" do
    assert NamingTemplate.match(
             compile!(@sonarr_episode),
             "s03x08-Human Nature (1)-Bluray-1080p.x264.DTS"
           ) == nil
  end

  test "rejects broken templates" do
    assert {:error, _reason} = NamingTemplate.compile("{Series Title")
  end
end

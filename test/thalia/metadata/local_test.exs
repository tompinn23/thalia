defmodule Thalia.Metadata.LocalTest do
  use ExUnit.Case, async: true

  alias Thalia.Metadata.{Info, Local}

  @moduletag :tmp_dir

  defp show(dir), do: %{item_id: 1, title: "Firefly", year: 2002, ids: %{}, dir: dir}

  defp write!(path, text) do
    File.mkdir_p!(Path.dirname(path))
    File.write!(path, text)
    path
  end

  test "reads a show's tvshow.nfo", %{tmp_dir: dir} do
    write!(Path.join(dir, "tvshow.nfo"), """
    <?xml version="1.0" encoding="UTF-8" standalone="yes"?>
    <tvshow>
      <title>Firefly</title>
      <outline>Space western.</outline>
      <genre>Drama</genre><genre></genre><genre>Sci-Fi</genre>
      <ratings>
        <rating name="imdb"><value>9.0</value></rating>
        <rating name="tvdb" default="true"><value>8.6</value></rating>
      </ratings>
      <premiered>2002-09-20</premiered>
      <studio>FOX</studio>
      <uniqueid type="tvdb" default="true">78874</uniqueid>
      <imdbid>tt0303461</imdbid>
      <thumb>https://thetvdb.com/?tab=series&id=78874</thumb>
    </tvshow>
    """)

    assert Local.show(%{}, show(dir)) ==
             {:ok,
              %Info{
                title: "Firefly",
                overview: "Space western.",
                genres: ["Drama", "Sci-Fi"],
                rating: 8.6,
                air_date: ~D[2002-09-20],
                network: "FOX",
                ids: %{"tvdb" => "78874", "imdb" => "tt0303461"}
              }}
  end

  test "knows nothing without an NFO, and fails on a broken one", %{tmp_dir: dir} do
    assert Local.show(%{}, show(dir)) == {:ok, %Info{}}
    assert Local.show(%{}, show(nil)) == {:ok, %Info{}}

    write!(Path.join(dir, "tvshow.nfo"), "<tvshow><title>Firefly</tvshow>")
    assert {:error, message} = Local.show(%{}, show(dir))
    assert message =~ "tvshow.nfo"
  end

  test "matches a multi-episode NFO to episodes by number", %{tmp_dir: dir} do
    season_dir = Path.join(dir, "Season 01")
    double = Path.join(season_dir, "Firefly - S01E01-E02.mkv")
    single = Path.join(season_dir, "Firefly - S01E03.mkv")

    write!(Path.join(season_dir, "season.nfo"), "<season><title>Season 1</title></season>")

    write!(Path.rootname(double) <> ".nfo", """
    <episodedetails><title>Serenity</title><episode>1</episode><aired>2002-12-20</aired></episodedetails>
    <episodedetails><title>Serenity, part 2</title><episode>2</episode><rating>8.9</rating></episodedetails>
    """)

    # No <episode>: it describes the first episode its file covers
    write!(
      Path.rootname(single) <> ".nfo",
      "<episodedetails><title>Bushwhacked</title></episodedetails>"
    )

    ref = %{
      item_id: 2,
      number: 1,
      dir: season_dir,
      episode_files: %{1 => [double], 2 => [double], 3 => [single], 4 => []}
    }

    assert {:ok, %{season: season, episodes: episodes}} = Local.season(%{}, show(dir), ref)
    assert season.title == "Season 1"
    assert Map.keys(episodes) == [1, 2, 3]
    assert episodes[1].title == "Serenity"
    assert episodes[1].air_date == ~D[2002-12-20]
    assert episodes[2].title == "Serenity, part 2"
    assert episodes[2].rating == 8.9
    assert episodes[3].title == "Bushwhacked"
  end

  test "finds a show's, season's and episode's artwork by its name", %{tmp_dir: dir} do
    season_dir = Path.join(dir, "Season 01")
    episode = Path.join(season_dir, "Firefly - S01E01.mkv")
    image = fn name -> write!(Path.join(dir, name), "image") end

    # The first extension wins, in the order jpg, jpeg, png, webp; names ignore case
    poster = image.("Poster.jpg")
    image.("poster.png")
    fanart = image.("fanart.jpeg")
    logo = image.("clearlogo.png")
    season_poster = image.("season01-poster.jpg")
    season_fanart = image.("Season 01/fanart.jpg")
    specials = image.("season-specials-poster.jpg")
    thumb = image.("Season 01/Firefly - S01E01-thumb.jpg")

    assert {:ok, %Info{images: images}} = Local.show(%{}, show(dir))
    assert images == %{"poster" => poster, "backdrop" => fanart, "logo" => logo}

    ref = %{item_id: 2, number: 1, dir: season_dir, episode_files: %{1 => [episode]}}
    assert {:ok, %{season: season, episodes: episodes}} = Local.season(%{}, show(dir), ref)
    # season01-poster.jpg in the show's folder before the season folder's own
    assert season.images == %{"poster" => season_poster, "backdrop" => season_fanart}
    assert %{1 => %Info{images: %{"thumb" => ^thumb}}} = episodes

    ref = %{item_id: 3, number: 0, dir: nil, episode_files: %{}}

    assert {:ok, %{season: %{images: %{"poster" => ^specials}}}} =
             Local.season(%{}, show(dir), ref)
  end

  test "a movie's artwork: named after its file, and its own folder's", %{tmp_dir: dir} do
    file = write!(Path.join(dir, "Alien (1979)/Alien (1979).mkv"), "")
    named = write!(Path.rootname(file) <> "-poster.jpg", "image")
    fanart = write!(Path.join(dir, "Alien (1979)/fanart.jpg"), "image")

    movie = %{
      item_id: 3,
      title: "Alien",
      year: 1979,
      ids: %{},
      dir: Path.dirname(file),
      files: [file]
    }

    assert {:ok, %Info{images: %{"poster" => ^named, "backdrop" => ^fanart}}} =
             Local.movie(%{}, movie)

    # In a library root, the folder's fanart.jpg isn't this movie's
    assert {:ok, %Info{images: images}} = Local.movie(%{}, %{movie | dir: nil})
    assert images == %{"poster" => named}
  end

  test "reads a movie's own NFO before the folder's, and URL NFOs", %{tmp_dir: dir} do
    file = Path.join(dir, "Alien (1979).mkv")
    movie = %{item_id: 3, title: "Alien", year: 1979, ids: %{}, dir: dir, files: [file]}

    write!(Path.join(dir, "movie.nfo"), "https://www.themoviedb.org/movie/348-alien")
    assert {:ok, %Info{ids: %{"tmdb" => "348"}}} = Local.movie(%{}, movie)

    write!(Path.rootname(file) <> ".nfo", """
    <movie><title>Alien</title><year>1979</year><id>tt0078748</id></movie>
    """)

    assert {:ok, %Info{title: "Alien", air_date: ~D[1979-01-01], ids: %{"imdb" => "tt0078748"}}} =
             Local.movie(%{}, movie)
  end
end

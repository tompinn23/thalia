defmodule Thalia.Media.LibraryNamingTest do
  use Thalia.DataCase, async: true

  alias Thalia.Media.LibraryNaming

  defp changeset(attrs), do: LibraryNaming.changeset(%LibraryNaming{}, attrs)

  test "accepts templates with their required tokens" do
    assert changeset(%{
             "show_folder" => "{Series TitleYear} {imdb-{ImdbId}}",
             "season_folder" => "Season {season:00}",
             "episode" => "{Series TitleYear} - S{season:00}E{episode:00} - {Episode CleanTitle}",
             "movie_folder" => "{Movie CleanTitle} ({Release Year})",
             "movie_file" => "{Movie CleanTitle} ({Release Year}) {[Quality Full]}"
           }).valid?
  end

  test "rejects templates missing their required token" do
    assert Map.keys(errors_on(changeset(%{"episode" => "{Series Title} - {Episode Title}"}))) ==
             [:episode]

    assert Map.keys(errors_on(changeset(%{"show_folder" => "Season {season}"}))) ==
             [:show_folder]
  end

  test "rejects templates that do not compile" do
    assert Map.keys(errors_on(changeset(%{"movie_file" => "{Movie Title"}))) == [:movie_file]
  end
end

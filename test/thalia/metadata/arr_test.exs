defmodule Thalia.Metadata.ArrTest do
  use ExUnit.Case, async: true

  alias Thalia.Metadata.Arr

  # Shaped like Sonarr's GET /api/v3/series
  @series [
    %{
      "title" => "Firefly",
      "year" => 2002,
      "path" => "/tv/Firefly (2002)/",
      "tvdbId" => 78874,
      "imdbId" => "tt0303461"
    },
    %{
      "title" => "Ghosts (US)",
      "year" => 2021,
      "path" => "D:\\TV\\Ghosts (US) (2021)",
      "tvdbId" => 0
    },
    %{"title" => "Law & Order", "year" => 0, "path" => "/tv/Law and Order", "imdbId" => ""}
  ]

  setup do
    %{index: Arr.index(@series, & &1["title"])}
  end

  defp ours(fields), do: Map.merge(%{ids: %{}, dir: nil, title: "nope", year: nil}, fields)

  test "matches by id first, then folder name, then title and year", %{index: index} do
    assert Arr.find(index, ours(%{ids: %{"imdb" => "tt0303461"}, title: "Ghosts (US)"})) ==
             "Firefly"

    assert Arr.find(index, ours(%{dir: "E:/TV/ghosts (us) (2021)"})) == "Ghosts (US)"
    assert Arr.find(index, ours(%{title: "FIREFLY!", year: 2002})) == "Firefly"
    assert Arr.find(index, ours(%{title: "Law and Order"})) == "Law & Order"
  end

  test "an unknown id, folder, or year doesn't match", %{index: index} do
    assert Arr.find(index, ours(%{ids: %{"tvdb" => "0"}})) == nil
    assert Arr.find(index, ours(%{title: "Firefly", year: 2003})) == nil
    assert Arr.find(index, ours(%{dir: "E:/TV/Serenity"})) == nil
  end
end

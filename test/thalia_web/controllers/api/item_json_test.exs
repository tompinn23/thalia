defmodule ThaliaWeb.API.ItemJSONTest do
  @moduledoc """
  Contract tests for the JSON view on its own, with fully populated structs:
  these don't depend on the backend being implemented.
  """
  use ExUnit.Case, async: true

  import ThaliaWeb.OpenAPI

  alias Thalia.Media.{Item, WatchState}
  alias ThaliaWeb.API.ItemJSON

  defp episode do
    %Item{
      id: 42,
      library_id: 1,
      parent_id: 41,
      type: :episode,
      title: "Second Hand News",
      sort_title: "second hand news",
      year: 2019,
      season_number: 1,
      episode_number: 2,
      imdb_id: "tt0436992",
      tmdb_id: "1234",
      tvdb_id: nil,
      added_at: ~U[2026-01-02 03:04:05Z],
      updated_at: ~U[2026-01-03 03:04:05Z],
      content_updated_at: ~U[2026-01-02 03:04:05Z],
      child_count: 0,
      episode_count: nil,
      duration_ms: 2_640_000,
      images: [:thumb, :backdrop],
      overview: "…",
      genres: ["Drama"],
      rating: 8.1,
      air_date: ~D[2019-05-01],
      network: "BBC One",
      watch: %WatchState{
        position_ms: 60_000,
        played: false,
        play_count: 0,
        last_played_at: ~U[2026-02-01 20:00:00Z]
      }
    }
  end

  test "an item matches the Item schema" do
    json = assert_schema(ItemJSON.data(episode()), "Item")
    assert json.addedAt == "2026-01-02T03:04:05Z"
    assert json.airDate == "2019-05-01"
    assert json.images == ["backdrop", "thumb"]
  end

  test "an item without watch state still has one, as the spec requires" do
    json = assert_schema(ItemJSON.data(%{episode() | watch: nil}), "Item")
    assert json.watch.positionMs == 0
  end

  test "a page matches the ItemPage schema" do
    page = %{items: [episode()], total: 1, limit: 100, offset: 0}
    assert_schema(ItemJSON.index(%{page: page}), "ItemPage")
  end
end

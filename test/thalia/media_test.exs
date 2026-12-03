defmodule Thalia.MediaTest do
  use Thalia.DataCase

  import Thalia.AccountsFixtures
  import Thalia.MediaFixtures

  alias Thalia.Media
  alias Thalia.Media.Item

  setup do
    library =
      library_fixture(:shows, "E:/TV", [
        "Firefly/Season 01/Firefly - S01E01 - Serenity.mkv",
        "Firefly/Season 01/Firefly - S01E02 - The Train Job.mkv",
        "Firefly/Season 02/Firefly - S02E01 - Bushwhacked.mkv",
        "Firefly/Specials/Firefly - S00E01 - Gag Reel.mkv",
        "Lost/Season 01/Lost - S01E01 - Pilot.mkv"
      ])

    %{library: library, scope: user_scope_fixture()}
  end

  defp episode(title), do: Repo.get_by!(Item, type: :episode, title: title)

  test "browsing a library counts each show's seasons and episodes", %{
    library: library,
    scope: scope
  } do
    page = Media.list_library_items(scope, library.id)

    assert [
             %Item{
               title: "Firefly",
               child_count: 3,
               episode_count: 4,
               content_updated_at: %DateTime{}
             },
             %Item{title: "Lost", child_count: 1, episode_count: 1}
           ] = page.items

    assert page.total == 2
    assert hd(page.items).watch.unplayed_count == 4
  end

  test "watching a show moves what plays next and what's watched", %{
    library: library,
    scope: scope
  } do
    firefly = Repo.get_by!(Item, type: :show, title: "Firefly")

    page = Media.get_show_page(scope, firefly.id, nil)
    assert Enum.map(page.seasons, & &1.title) == ["Season 1", "Season 2", "Specials"]
    assert page.up_next.episode.title == "Serenity"
    assert Enum.map(page.episodes, & &1.title) == ["Serenity", "The Train Job"]

    {:ok, played} = Media.set_watched(scope, episode("Serenity").id, true)
    assert %{played: true, play_count: 1} = played.watch
    assert Media.get_show_page(scope, firefly.id, nil).up_next.episode.title == "The Train Job"

    {:ok, partway} = Media.report_progress(scope, episode("The Train Job").id, 300_000)
    assert %{position_ms: 300_000, played: false} = partway.watch

    assert [%{item: %Item{title: "The Train Job"}, show: %Item{title: "Firefly"}}] =
             Media.dashboard(scope).continue_watching

    {:ok, finished} = Media.report_progress(scope, episode("The Train Job").id, 1_400_000)
    assert %{position_ms: 0, played: true, play_count: 1} = finished.watch

    season_one = Repo.get_by!(Item, type: :season, parent_id: firefly.id, season_number: 1)
    {:ok, _} = Media.set_watched(scope, season_one.id, true)
    {:ok, _} = Media.set_watched(scope, episode("Bushwhacked").id, true)
    # Specials count too: a show is watched when every episode is.
    {:ok, _} = Media.set_watched(scope, episode("Gag Reel").id, true)

    assert [%Item{title: "Firefly"}] =
             Media.list_library_items(scope, library.id, watch: :watched).items

    assert [%Item{title: "Lost"}] =
             Media.list_library_items(scope, library.id, watch: :unwatched).items

    {:ok, unplayed} = Media.set_watched(scope, firefly.id, false)
    assert unplayed.watch.unplayed_count == 4
  end

  test "a next-up episode opened and left within a minute stays next up", %{scope: scope} do
    firefly = Repo.get_by!(Item, type: :show, title: "Firefly")
    {:ok, _} = Media.set_watched(scope, episode("Serenity").id, true)
    {:ok, _} = Media.report_progress(scope, episode("The Train Job").id, 20_000)

    assert [%{item: %Item{title: "The Train Job"}}] = Media.dashboard(scope).continue_watching
    assert [%Item{title: "The Train Job"}] = Media.continue_watching(scope, []).items
    assert Media.get_show_page(scope, firefly.id, nil).up_next.episode.title == "The Train Job"
  end

  test "each user has their own progress", %{scope: scope} do
    {:ok, _} = Media.set_watched(scope, episode("Pilot").id, true)

    other = user_scope_fixture()
    refute Media.get_watch_info(other, episode("Pilot").id).item.watch.played
  end

  test "watch info has the episode's season, show and files", %{scope: scope} do
    info = Media.get_watch_info(scope, episode("Serenity").id)

    assert %{season: %Item{title: "Season 1"}, show: %Item{title: "Firefly"}} = info
    assert [%{path: "E:/TV/Firefly/Season 01/Firefly - S01E01 - Serenity.mkv"}] = info.files
    assert info.item.duration_ms == 1_500_000
  end

  test "the next episode crosses into the next numbered season", %{scope: scope} do
    assert Media.next_episode(scope, episode("Serenity")).title == "The Train Job"
    assert Media.next_episode(scope, episode("The Train Job")).title == "Bushwhacked"
    assert Media.next_episode(scope, episode("Bushwhacked")) == nil
  end

  test "search matches titles anywhere, ignoring case", %{scope: scope} do
    assert [%Item{title: "Firefly"}] = Media.search(scope, "FLY").items
    assert Media.search(scope, "100%").items == []
  end

  test "shows and seasons can't report progress", %{scope: scope} do
    show = Repo.get_by!(Item, type: :show, title: "Lost")
    assert Media.report_progress(scope, show.id, 1000) == {:error, :not_playable}
    assert Media.report_progress(scope, -1, 1000) == {:error, :not_found}
  end
end

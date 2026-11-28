defmodule Thalia.LibrariesTest do
  use Thalia.DataCase

  import Thalia.AccountsFixtures

  alias Thalia.Libraries
  alias Thalia.Media.Library

  setup do
    library = Repo.insert!(%Library{name: "TV", type: :shows})
    %{library: library, scope: user_scope_fixture(admin_fixture())}
  end

  test "naming templates are checked and can be cleared", %{library: library, scope: scope} do
    naming = %{
      show_folder: nil,
      season_folder: "Season {season:00}",
      episode: nil,
      movie_folder: nil,
      movie_file: nil
    }

    assert {:ok, %{naming: %{season_folder: "Season {season:00}"}}} =
             Libraries.update_naming(scope, library.id, naming)

    assert {:error, %Ecto.Changeset{}} =
             Libraries.update_naming(scope, library.id, %{naming | season_folder: "Season"})

    assert {:ok, %{naming: nil}} = Libraries.update_naming(scope, library.id, nil)
  end

  test "automation is replaced as a whole", %{library: library, scope: scope} do
    assert {:ok, %{scan_interval_minutes: 60, auto_trickplay: true}} =
             Libraries.update_automation(scope, library.id, %{
               scan_interval_minutes: 60,
               auto_trickplay: true
             })

    assert {:ok, %{scan_interval_minutes: nil}} =
             Libraries.update_automation(scope, library.id, %{
               scan_interval_minutes: nil,
               auto_trickplay: false
             })

    assert {:error, %Ecto.Changeset{}} =
             Libraries.update_automation(scope, library.id, %{
               scan_interval_minutes: 1,
               auto_trickplay: false
             })

    assert Libraries.update_automation(scope, -1, %{auto_trickplay: false}) ==
             {:error, :not_found}
  end
end

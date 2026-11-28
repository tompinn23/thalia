defmodule Thalia.ListsTest do
  use Thalia.DataCase

  import Thalia.AccountsFixtures
  import Thalia.MediaFixtures

  alias Thalia.Lists
  alias Thalia.Media.Item

  setup do
    library_fixture(:shows, "E:/TV", [
      "Firefly/Season 01/Firefly - S01E01 - Serenity.mkv",
      "Firefly/Season 01/Firefly - S01E02 - The Train Job.mkv"
    ])

    %{scope: user_scope_fixture()}
  end

  defp id(type, title), do: Repo.get_by!(Item, type: type, title: title).id

  test "a playlist keeps its owner's episodes in order", %{scope: scope} do
    {:ok, list} = Lists.create_list(scope, :playlist, "  Road trip ")
    assert list.name == "Road trip"

    serenity = id(:episode, "Serenity")
    train_job = id(:episode, "The Train Job")

    assert {:ok, %{added: 2}} = Lists.add_items(scope, :playlist, list.id, [serenity, train_job])

    assert {:ok, %{added: 0, list: %{item_count: 2}}} =
             Lists.add_items(scope, :playlist, list.id, [serenity])

    {:ok, _} = Lists.set_items(scope, list.id, [train_job, serenity])
    view = Lists.get_list(scope, :playlist, list.id)
    assert Enum.map(view.items, & &1.title) == ["The Train Job", "Serenity"]
    assert view.list.cover_item_ids == [train_job, serenity]

    assert Lists.add_items(scope, :playlist, list.id, [id(:show, "Firefly")]) ==
             {:error, :wrong_item_type}

    assert :ok = Lists.remove_item(scope, :playlist, list.id, serenity)
    assert Lists.remove_item(scope, :playlist, list.id, serenity) == {:error, :not_found}

    other = user_scope_fixture()
    assert Lists.list_lists(other, :playlist) == []
    assert Lists.get_list(other, :playlist, list.id) == nil
  end

  test "only admins change collections, which hold shows", %{scope: scope} do
    assert Lists.create_list(scope, :collection, "Space") == {:error, :forbidden}

    admin = user_scope_fixture(admin_fixture())
    {:ok, list} = Lists.create_list(admin, :collection, "Space")

    assert {:ok, %{added: 1}} =
             Lists.add_items(admin, :collection, list.id, [id(:show, "Firefly")])

    assert [%{name: "Space", item_count: 1}] = Lists.list_lists(scope, :collection)
    assert Lists.delete_list(scope, :collection, list.id) == {:error, :forbidden}
    assert :ok = Lists.delete_list(admin, :collection, list.id)
  end
end

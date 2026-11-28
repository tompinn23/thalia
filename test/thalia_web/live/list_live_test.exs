defmodule ThaliaWeb.ListLiveTest do
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest
  import Thalia.AccountsFixtures

  describe "as a user" do
    setup :register_and_log_in_user

    test "anyone can make a playlist", %{conn: conn} do
      {:ok, view, _html} = live(conn, ~p"/playlists")
      assert has_element?(view, "#no-lists")

      view |> form("#new-list-form", list: %{name: "Road trip"}) |> render_submit()

      [list] = Thalia.Repo.all(Thalia.Lists.ItemList)
      assert has_element?(view, "#lists-#{list.id}")
      refute has_element?(view, "#no-lists")
    end

    test "only admins can make collections", %{conn: conn} do
      {:ok, view, _html} = live(conn, ~p"/collections")
      refute has_element?(view, "#new-list-form")
    end

    test "a missing list says so", %{conn: conn} do
      {:ok, view, _html} = live(conn, ~p"/playlists/1")
      assert has_element?(view, "#no-list")
    end
  end

  test "admins can make collections", %{conn: conn} do
    {:ok, view, _html} = conn |> log_in_user(admin_fixture()) |> live(~p"/collections")
    assert has_element?(view, "#new-list-form")
  end
end

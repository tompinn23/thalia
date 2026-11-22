defmodule ThaliaWeb.BrowseLiveTest do
  @moduledoc """
  The browsing pages, against the stub backend: they render their empty and
  not-found states. When you implement Thalia.Media, add tests here that
  check real content shows up.
  """
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest

  setup :register_and_log_in_user

  test "the browsing pages need a signed-in user", %{} do
    conn = build_conn()
    assert {:error, {:redirect, %{to: "/users/log-in"}}} = live(conn, ~p"/")
    assert {:error, {:redirect, %{to: "/users/log-in"}}} = live(conn, ~p"/libraries/1")
  end

  test "home says there are no libraries yet", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/")
    assert has_element?(view, "#no-libraries")
    assert has_element?(view, "#sidebar")
    assert has_element?(view, "#nav-search")
  end

  test "the sidebar search goes to the search page", %{conn: conn} do
    {:ok, view, _html} = live(conn, ~p"/")

    assert {:error, {:live_redirect, %{to: "/search?q=alien"}}} =
             view |> form("#nav-search", %{q: " alien "}) |> render_submit()
  end

  test "pages for things that don't exist say so", %{conn: conn} do
    for {path, id} <- [
          {~p"/libraries/1", "#no-library"},
          {~p"/movies/1", "#no-movie"},
          {~p"/shows/1", "#no-show"},
          {~p"/watch/1", "#nothing-to-play"},
          {~p"/play/1", "#cant-play"},
          {~p"/libraries/oops", "#no-library"}
        ] do
      {:ok, view, _html} = live(conn, path)
      assert has_element?(view, id), "expected #{id} on #{path}"
    end
  end

  describe "search" do
    test "typing patches the URL", %{conn: conn} do
      {:ok, view, _html} = live(conn, ~p"/search")
      view |> form("#search-form", %{q: "alien"}) |> render_change()
      assert_patch(view, ~p"/search?q=alien")
      assert has_element?(view, "#search-results")
    end
  end
end

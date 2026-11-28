defmodule ThaliaWeb.AdminLiveTest do
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest
  import Thalia.AccountsFixtures

  @pages [
    {"/admin", "#libraries"},
    {"/admin/tasks", "#tasks-idle"},
    {"/admin/health", "#no-health"},
    {"/admin/server", "#server-info"},
    {"/admin/playback", "#nothing-playing"},
    {"/admin/users", "#no-users"},
    {"/admin/apps", "#no-apps"},
    {"/admin/security", "#audit"}
  ]

  test "people who aren't admins are sent home", %{conn: conn} do
    conn = log_in_user(conn, user_fixture())

    for {path, _id} <- @pages do
      assert {:error, {:redirect, %{to: "/", flash: flash}}} = live(conn, path)
      assert flash["error"] =~ "Only admins"
    end
  end

  describe "as an admin" do
    setup %{conn: conn} do
      %{conn: log_in_user(conn, admin_fixture())}
    end

    test "every admin page renders", %{conn: conn} do
      for {path, id} <- @pages do
        {:ok, view, _html} = live(conn, path)
        assert has_element?(view, id), "expected #{id} on #{path}"
        assert has_element?(view, ~s(#sidebar a[href="/admin/users"]))
      end
    end

    @tag :tmp_dir
    test "adding a library shows it and scans it", %{conn: conn, tmp_dir: tmp_dir} do
      Thalia.Libraries.subscribe_scans()
      {:ok, view, _html} = live(conn, ~p"/admin")
      view |> element("#add-library") |> render_click()

      view
      |> form("#add-library-form", library: %{name: "TV", type: "shows", roots: tmp_dir})
      |> render_submit()

      [library] = Thalia.Repo.all(Thalia.Media.Library)
      assert has_element?(view, "#library-#{library.id}")

      # The form scans straight away by default. The scan runs in the app-wide scanner, so
      # wait for it to finish: its writes must not outlive this test's sandbox.
      library_id = library.id
      assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 5_000
    end

    test "scan progress arrives over PubSub", %{conn: conn} do
      {:ok, view, _html} = live(conn, ~p"/admin/tasks")

      Thalia.Libraries.broadcast_scan(%Thalia.Libraries.Scan{
        id: 1,
        library_id: 1,
        status: :running
      })

      # The page reloads the (still empty) overview; it should survive the message.
      assert has_element?(view, "#tasks-idle")
    end
  end
end

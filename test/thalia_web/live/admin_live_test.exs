defmodule ThaliaWeb.AdminLiveTest do
  use ThaliaWeb.ConnCase

  import Phoenix.LiveViewTest
  import Thalia.AccountsFixtures

  @pages [
    {"/admin", "#libraries"},
    {"/admin/metadata", "#metadata"},
    {"/admin/tasks", "#tasks-idle"},
    {"/admin/health", "#no-health"},
    {"/admin/server", "#server-info"},
    {"/admin/playback", "#nothing-playing"},
    {"/admin/users", "#users"},
    # The built-in apps, made as the app starts.
    {"/admin/apps", ~s(#apps [id^="app-"])},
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

    test "the playback page shows what the hardware can do", %{conn: conn} do
      # Waits for the startup probe, which the page never does.
      _capabilities = Thalia.Transcode.Capabilities.get()

      {:ok, view, _html} = live(conn, "/admin/playback")
      assert has_element?(view, "#hardware-report")
      refute has_element?(view, "#no-hardware")

      report = Thalia.Server.hardware_report(Thalia.AccountsFixtures.user_scope_fixture())
      assert report.ffmpeg_version =~ ~r/^\d+\.\d+/
      assert %{codec: "h264"} = Enum.find(report.encoders, &(&1.codec == "h264"))
      assert report.cpu_tone_mapping
      caps = Thalia.Transcode.Capabilities.get()
      assert length(report.tone_mappers) == MapSet.size(caps.tone_mappers)
      # Counts are whatever other tests left playing: only the shape is certain.
      assert %{transcodes: n, max_transcodes: nil} = report.load
      assert is_integer(n)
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

    @tag :tmp_dir
    test "refreshing a library's metadata says how it went", %{conn: conn, tmp_dir: tmp_dir} do
      scope = Thalia.Accounts.Scope.for_user(admin_fixture())

      {:ok, library} =
        Thalia.Libraries.create_library(scope, %{
          "name" => "Movies",
          "type" => "movies",
          "roots" => [tmp_dir]
        })

      Thalia.Metadata.Refresher.subscribe()
      {:ok, view, _html} = live(conn, ~p"/admin")
      view |> element("#refresh-metadata-#{library.id}") |> render_click()

      library_id = library.id
      assert_receive {:metadata_refresh, ^library_id, {:done, %{movies: 0}}}, 5_000
      assert has_element?(view, "#flash-info")
      refute has_element?(view, "#refresh-metadata-#{library.id}[disabled]")
    end

    @tag :tmp_dir
    test "a library can be renamed, and deleted with all it holds", %{conn: conn, tmp_dir: dir} do
      scope = Thalia.Accounts.Scope.for_user(admin_fixture())
      movie = Path.join(dir, "Alien (1979)/Alien (1979).mkv")
      File.mkdir_p!(Path.dirname(movie))
      File.cp!("test/fixtures/media/sample.mkv", movie)
      File.write!(Path.rootname(movie) <> ".en.srt", "")

      {:ok, library} =
        Thalia.Libraries.create_library(scope, %{
          "name" => "Movies",
          "type" => "movies",
          "roots" => [dir]
        })

      Thalia.Libraries.subscribe_scans()
      {:ok, _scan} = Thalia.Libraries.start_scan(scope, library.id)
      library_id = library.id
      assert_receive {:scan, %{library_id: ^library_id, status: :completed}}, 5_000
      assert Thalia.Repo.aggregate(Thalia.Media.Item, :count) == 1

      {:ok, view, _html} = live(conn, ~p"/admin")

      view
      |> element("#library-name-#{library.id}")
      |> render_hook("start_rename", %{id: library.id})

      view |> form("#rename-#{library.id}", library: %{name: "Films"}) |> render_submit()
      assert has_element?(view, "#library-name-#{library.id}")
      assert Thalia.Repo.get!(Thalia.Media.Library, library.id).name == "Films"

      view |> element("#delete-library-#{library.id}") |> render_click()
      refute has_element?(view, "#library-#{library.id}")

      for schema <- [
            Thalia.Media.Library,
            Thalia.Media.MediaFile,
            Thalia.Media.Item,
            Thalia.Media.SubtitleFile,
            Thalia.Libraries.Scan
          ] do
        assert Thalia.Repo.aggregate(schema, :count) == 0, "#{inspect(schema)} rows are left"
      end

      assert File.exists?(movie)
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

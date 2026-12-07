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
    {"/admin/security", "#audit"},
    {"/admin/logs", "#log-events"}
  ]

  test "people who aren't admins are sent home", %{conn: conn} do
    conn = log_in_user(conn, user_fixture())

    for {path, _id} <- @pages do
      assert {:error, {:redirect, %{to: "/", flash: flash}}} = live(conn, path)
      assert flash["error"] =~ "Only admins"
    end
  end

  test "admins signed in more than 10 minutes ago sign in again, then come back", %{conn: conn} do
    stale = DateTime.add(DateTime.utc_now(:second), -11, :minute)
    conn = log_in_user(conn, admin_fixture(), token_authenticated_at: stale)

    for {path, _id} <- @pages do
      conn = get(conn, path)
      assert redirected_to(conn) == ~p"/users/log-in"
      assert get_session(conn, :user_return_to) == path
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
    test "adding an audiobook library: no naming templates or trickplay", %{
      conn: conn,
      tmp_dir: tmp_dir
    } do
      Thalia.Libraries.subscribe_scans()
      {:ok, view, _html} = live(conn, ~p"/admin")
      view |> element("#add-library") |> render_click()

      view
      |> form("#add-library-form", library: %{type: "audiobooks"})
      |> render_change()

      refute has_element?(view, "#add-library-form input[name='library[with_naming]']")
      refute has_element?(view, "#add-library-form input[name='library[auto_trickplay]']")

      view
      |> form("#add-library-form", library: %{name: "Books", type: "audiobooks", roots: tmp_dir})
      |> render_submit()

      [library] = Thalia.Repo.all(Thalia.Media.Library)
      assert library.type == :audiobooks
      assert has_element?(view, "#library-#{library.id}")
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

    test "the addresses apps use can be detected, added, removed and made automatic again",
         %{conn: conn} do
      server = Application.get_env(:thalia, :server, [])
      on_exit(fn -> Application.put_env(:thalia, :server, server) end)
      issuer = "endpoint-" <> String.replace(Thalia.OAuth.issuer(), ~r/[^A-Za-z0-9]+/, "-")

      {:ok, view, _html} = live(conn, ~p"/admin/server")
      assert has_element?(view, "##{issuer}")
      refute has_element?(view, "#reset-endpoints")

      view |> element("#detect-addresses") |> render_click()
      assert has_element?(view, "#detected-addresses")

      view
      |> form("#add-endpoint-form", endpoint: %{url: "https://media.example.com"})
      |> render_submit()

      assert has_element?(view, "#endpoint-https-media-example-com")
      assert has_element?(view, "#reset-endpoints")
      assert "https://media.example.com" in Thalia.Server.endpoints()

      view |> element("#remove-endpoint-https-media-example-com") |> render_click()
      refute has_element?(view, "#endpoint-https-media-example-com")

      view |> form("#add-endpoint-form", endpoint: %{url: "not an address"}) |> render_submit()
      assert has_element?(view, "#flash-error")

      view |> element("#reset-endpoints") |> render_click()
      refute has_element?(view, "#reset-endpoints")
      assert has_element?(view, "##{issuer}")
    end

    @tag :capture_log
    test "the log page shows what's been logged, newest first", %{conn: conn} do
      require Logger
      marker = "log page test #{System.unique_integer([:positive])}"
      Logger.warning(marker <> " first")
      Logger.error(marker <> " second
with a second line")
      :ok = Thalia.Logs.sync()

      assert [%{level: :error, message: second}, %{level: :warning} | _] =
               Thalia.Logs.recent(:warning, 500)

      assert second == marker <> " second
with a second line"

      {:ok, view, _html} = live(conn, ~p"/admin/logs")
      assert has_element?(view, "#log-events li", marker <> " first")

      view |> form("#log-filter", filter: %{level: "error"}) |> render_change()
      refute has_element?(view, "#log-events li", marker <> " first")
      assert has_element?(view, "#log-events li", marker <> " second")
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

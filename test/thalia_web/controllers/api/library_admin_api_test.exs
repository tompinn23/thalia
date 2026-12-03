defmodule ThaliaWeb.API.LibraryAdminAPITest do
  @moduledoc """
  Libraries managed over the API, as the iOS app's admin screens do: making one, its naming
  templates and settings, its folders, scans, the task snapshot and the trickplay queue. Every
  JSON response is checked against priv/openapi.yaml.
  """
  use ThaliaWeb.ConnCase

  import ThaliaWeb.OpenAPI
  import Thalia.AccountsFixtures

  @moduletag :tmp_dir

  defp write(conn),
    do:
      conn |> put_req_header("x-csrf", "1") |> put_req_header("content-type", "application/json")

  setup %{conn: conn} do
    Thalia.Libraries.subscribe_scans()
    %{conn: log_in_user(conn, admin_fixture())}
  end

  # Scans run in the scanner's process: let each one finish before the test does.
  defp await_scans(library_id) do
    receive do
      {:scan, %{library_id: ^library_id, status: status}} when status in [:queued, :running] ->
        await_scans(library_id)

      {:scan, %{library_id: ^library_id}} ->
        if Thalia.Scanner.list_scans() == [], do: :ok, else: await_scans(library_id)
    after
      10_000 -> flunk("library #{library_id}'s scans didn't finish")
    end
  end

  test "an admin makes and changes a library", %{conn: conn, tmp_dir: dir} do
    tv = Path.join(dir, "TV")
    more = Path.join(dir, "More TV")
    Enum.each([tv, more, Path.join(tv, "Inside")], &File.mkdir_p!/1)

    body = Jason.encode!(%{name: "TV", type: "shows", roots: [tv], autoTrickplay: false})
    library = conn |> write() |> post("/api/v1/libraries", body) |> json_response(201)
    assert_schema(library, "Library")
    id = library["id"]

    # A folder inside one a library reads would be scanned twice.
    inside = Jason.encode!(%{name: "Again", type: "shows", roots: [Path.join(tv, "Inside")]})
    conn |> write() |> post("/api/v1/libraries", inside) |> json_response(409)

    naming =
      Jason.encode!(%{seasonFolder: "Season {season}", episode: "{Series Title} - {episode}"})

    named =
      conn |> write() |> put("/api/v1/libraries/#{id}/naming", naming) |> json_response(200)

    assert_schema(named, "Library")
    assert named["naming"]["seasonFolder"] == "Season {season}"

    unreadable = Jason.encode!(%{seasonFolder: "Season"})
    conn |> write() |> put("/api/v1/libraries/#{id}/naming", unreadable) |> json_response(400)

    settings = Jason.encode!(%{scanIntervalMinutes: 60, autoTrickplay: false})

    assert %{"scanIntervalMinutes" => 60} =
             conn
             |> write()
             |> put("/api/v1/libraries/#{id}/settings", settings)
             |> json_response(200)

    added =
      conn
      |> write()
      |> post("/api/v1/libraries/#{id}/roots", Jason.encode!(%{path: more}))
      |> json_response(201)

    assert length(added["roots"]) == 2
    [first, second] = added["roots"]

    left =
      conn
      |> write()
      |> delete("/api/v1/libraries/#{id}/roots/#{second["id"]}")
      |> json_response(200)

    assert left["roots"] == [first]

    conn
    |> write()
    |> delete("/api/v1/libraries/#{id}/roots/#{first["id"]}")
    |> json_response(409)

    await_scans(id)

    scan = conn |> write() |> post("/api/v1/libraries/#{id}/scans") |> json_response(202)
    assert_schema(scan, "Scan")
    await_scans(id)

    assert %{"status" => "completed"} =
             shown = conn |> get("/api/v1/scans/#{scan["id"]}") |> json_response(200)

    assert_schema(shown, "Scan")
    listed = conn |> get("/api/v1/libraries/#{id}/scans") |> json_response(200)
    Enum.each(listed, &assert_schema(&1, "Scan"))
    assert scan["id"] in Enum.map(listed, & &1["id"])

    conn |> get("/api/v1/scans/999999") |> json_response(404)
    conn |> write() |> post("/api/v1/libraries/999999/scans") |> json_response(404)

    assert %{"queued" => 0} =
             conn |> write() |> post("/api/v1/libraries/#{id}/trickplay") |> json_response(202)

    tasks = conn |> get("/api/v1/tasks") |> json_response(200)
    assert_schema(tasks, "Tasks")
    assert %{"metadata" => %{"running" => [], "failed" => []}} = tasks

    assert %{"dropped" => 0} =
             conn |> write() |> delete("/api/v1/trickplay/queue") |> json_response(200)
  end

  test "only accounts that manage libraries may change them", %{tmp_dir: dir} do
    conn = log_in_user(build_conn(), user_fixture())
    body = Jason.encode!(%{name: "TV", type: "shows", roots: [dir]})
    conn |> write() |> post("/api/v1/libraries", body) |> json_response(403)
    conn |> get("/api/v1/tasks") |> json_response(403)
  end
end

defmodule ThaliaWeb.API.ScanController do
  @moduledoc """
  Library scans (`Thalia.Libraries`):

    * `GET /api/v1/libraries/:libraryId/scans` (`listScans`, `library:read`): the newest 20
    * `POST /api/v1/libraries/:libraryId/scans` (`startScan`, `library:manage`): 409 with the
      queued or running scan's id in `details.scanId` when there is one
    * `GET /api/v1/scans/:scanId` (`getScan`, `library:read`)
    * `GET /api/v1/scans/events` (`scanEvents`, `library:read`): a server-sent event stream, a
      `scan` event per change to any scan, the queued and running ones first, and a comment
      every 15 s so idle connections survive proxies
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Libraries
  alias ThaliaWeb.API.{Params, ScanJSON}

  action_fallback ThaliaWeb.API.FallbackController

  @keepalive_ms 15_000

  plug :require_scope, "library:read" when action in [:index, :show, :events]
  plug :require_scope, "library:manage" when action == :create

  def index(conn, %{"libraryId" => library_id}) do
    with {:ok, id} <- Params.id(library_id),
         {:ok, scans} <- Libraries.list_scans(scope(conn), id) do
      render(conn, :index, scans: scans)
    end
  end

  def create(conn, %{"libraryId" => library_id}) do
    with {:ok, id} <- Params.id(library_id) do
      case Libraries.start_scan(scope(conn), id) do
        {:ok, scan} ->
          conn |> put_status(:accepted) |> render(:show, scan: scan)

        {:error, :already_scanning} ->
          {:ok, [scan | _]} = Libraries.list_scans(scope(conn), id)
          {:error, {:already_scanning, id, scan.id}}

        error ->
          error
      end
    end
  end

  def show(conn, %{"scanId" => scan_id}) do
    with {:ok, id} <- Params.id(scan_id),
         %{} = scan <- Libraries.get_scan(scope(conn), id) do
      render(conn, :show, scan: scan)
    end
  end

  def events(conn, _params) do
    # Subscribed before the snapshot, so no change falls between the two.
    Libraries.subscribe_scans()

    conn =
      conn
      |> put_resp_content_type("text/event-stream")
      |> put_resp_header("cache-control", "no-cache")
      |> send_chunked(200)

    conn |> send_scans(Libraries.list_active_scans(scope(conn))) |> stream(conn)
  end

  # Until the client goes away, when chunk/2 starts failing; the response ends with it.
  defp stream({:error, _closed}, conn), do: conn

  defp stream({:ok, conn}, _conn) do
    receive do
      {:scan, scan} -> conn |> send_scans([scan]) |> stream(conn)
    after
      @keepalive_ms -> conn |> chunk(": keepalive\n\n") |> stream(conn)
    end
  end

  defp send_scans(conn, scans) do
    Enum.reduce_while(scans, {:ok, conn}, fn scan, {:ok, conn} ->
      event = "event: scan\nid: #{scan.id}\ndata: #{Jason.encode!(ScanJSON.data(scan))}\n\n"

      case chunk(conn, event) do
        {:ok, conn} -> {:cont, {:ok, conn}}
        {:error, _closed} = closed -> {:halt, closed}
      end
    end)
  end

  defp scope(conn), do: conn.assigns.current_scope
end

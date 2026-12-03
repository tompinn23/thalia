defmodule ThaliaWeb.API.SessionController do
  @moduledoc """
  An HLS session (`Thalia.Transcode`): `GET /api/v1/sessions/:sessionId/master.m3u8`,
  `index.m3u8`, `init.mp4` and `<n>.m4s` / `<n>.ts`, and `DELETE /api/v1/sessions/:sessionId`.
  A session is its owner's (and admins'): to anyone else it's a 404.

  A segment not written yet is waited for up to 20 s, then 503 with `Retry-After`; a failed
  session is 500 with ffmpeg's last words, and one closed meanwhile 410.

  Players fetch it with the bearer token, the browser's cookie, or the media token (`?t=`,
  `Thalia.MediaTokens`) the playback response's URL carries; the playlists put that token on
  every URI they list.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Transcode
  alias Thalia.Transcode.Session

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  @wait :timer.seconds(20)
  @m3u8 "application/vnd.apple.mpegurl"

  def show(conn, %{"sessionId" => id, "name" => name}) do
    with {:ok, pid} <- Transcode.get_session(conn.assigns.current_scope, id) do
      serve(conn, pid, name)
    end
  end

  def delete(conn, %{"sessionId" => id}) do
    with :ok <- Transcode.close_session(conn.assigns.current_scope, id) do
      send_resp(conn, 204, "")
    end
  end

  defp serve(conn, pid, "master.m3u8"),
    do: playlist(conn, Session.master_playlist(pid, query(conn)))

  defp serve(conn, pid, "index.m3u8"),
    do: playlist(conn, Session.media_playlist(pid, query(conn)))

  defp serve(conn, pid, "init.mp4") do
    with {:ok, path} <- wait(Session.init_segment(pid, @wait)) do
      send_files(conn, [path], "video/mp4")
    end
  end

  defp serve(conn, pid, name) do
    with [_, n, extension] <- Regex.run(~r/\A(\d{1,9})\.(m4s|ts)\z/, name) || {:error, :not_found},
         {:ok, paths} <- wait(Session.segment(pid, String.to_integer(n), @wait)),
         true <- Path.extname(hd(paths)) == "." <> extension || {:error, :not_found} do
      send_files(conn, paths, if(extension == "ts", do: "video/mp2t", else: "video/mp4"))
    end
  end

  # The player came with a media token: hand it on in every URI, so it sends it back.
  defp query(%Plug.Conn{assigns: %{media_token: token}}), do: "?t=" <> token
  defp query(_conn), do: ""

  defp playlist(conn, text) do
    conn
    |> put_resp_content_type(@m3u8, nil)
    |> put_resp_header("cache-control", "no-cache")
    |> send_resp(200, text)
  end

  # The session's answers as the fallback controller's errors.
  defp wait({:ok, _} = ok), do: ok
  defp wait({:error, :not_found}), do: {:error, :not_found}
  defp wait({:error, :timeout}), do: {:error, :not_ready}
  defp wait({:error, :closed}), do: {:error, :gone}
  defp wait({:error, {:failed, why}}), do: {:error, {:failed, "The session failed: #{why}"}}

  # The files one after another as one response. Segments never change once written, and their
  # URLs are per session, so they cache.
  defp send_files(conn, paths, content_type) do
    conn =
      conn
      |> put_resp_content_type(content_type, nil)
      |> put_resp_header("cache-control", "private, max-age=3600")

    case paths do
      [path] ->
        send_file(conn, 200, path)

      paths ->
        size = paths |> Enum.map(&File.stat!(&1).size) |> Enum.sum()

        conn =
          conn |> put_resp_header("content-length", Integer.to_string(size)) |> send_chunked(200)

        Enum.reduce_while(paths, conn, fn path, conn ->
          case chunk(conn, File.read!(path)) do
            {:ok, conn} -> {:cont, conn}
            # players drop connections all the time: seeking, switching, closing the tab
            {:error, :closed} -> {:halt, conn}
          end
        end)
    end
  end
end

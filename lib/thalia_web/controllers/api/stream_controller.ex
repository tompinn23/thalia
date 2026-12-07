defmodule ThaliaWeb.API.StreamController do
  @moduledoc """
  Direct play (`streamFile`): `GET` and `HEAD /api/v1/files/:fileId/stream`, a
  media file's bytes exactly as they are on disk, with range requests so
  players can seek, and validators from the file on disk now, not from the last
  scan (see `ThaliaWeb.FileResponse`).

  Players send the bearer token, the browser its session cookie, or anything
  handed the playback response's URL its media token (`?t=`, `Thalia.MediaTokens`).
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Media
  alias ThaliaWeb.FileResponse

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  @content_types %{
    ".mkv" => "video/x-matroska",
    ".mk3d" => "video/x-matroska",
    ".webm" => "video/webm",
    ".mp4" => "video/mp4",
    ".m4v" => "video/mp4",
    ".mov" => "video/quicktime",
    ".avi" => "video/x-msvideo",
    ".wmv" => "video/x-ms-wmv",
    ".ts" => "video/mp2t",
    ".m2ts" => "video/mp2t",
    ".mts" => "video/mp2t",
    ".mpg" => "video/mpeg",
    ".mpeg" => "video/mpeg",
    ".flv" => "video/x-flv",
    ".ogv" => "video/ogg",
    ".3gp" => "video/3gpp"
  }

  def show(conn, %{"fileId" => file_id}) do
    with id when is_integer(id) <-
           ThaliaWeb.MediaHelpers.parse_id(file_id) || {:error, :not_found},
         {:ok, path} <- Media.file_path(conn.assigns.current_scope, id) do
      FileResponse.send(conn, path, content_type(path), Path.basename(path), :inline)
    end
  end

  defp content_type(path),
    do:
      Map.get(
        @content_types,
        path |> Path.extname() |> String.downcase(),
        "application/octet-stream"
      )
end

defmodule ThaliaWeb.API.TrickplayController do
  @moduledoc """
  A file's scrub-bar thumbnails (`Thalia.Trickplay`): `GET /api/v1/files/:fileId/trickplay`
  (`getTrickplay`) says how they're laid out and where the sheets are, and
  `GET /api/v1/files/:fileId/trickplay/:name` (`getTrickplaySheet`) is one sheet, `<n>.jpg`.
  Both serve only what `Thalia.Trickplay.Queue` has made: until then, 404.

  With `?mediaTokens=true` the sheet URLs carry a media token (`?t=`, `Thalia.MediaTokens`), for a
  player that can't send an `Authorization` header.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.{Media, MediaTokens}
  alias Thalia.Trickplay

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  def show(conn, %{"fileId" => file_id} = params) do
    with {:ok, file} <- file(conn, file_id),
         {:ok, layout} <- Trickplay.made_layout(file) do
      query =
        if params["mediaTokens"] == "true",
          do:
            "?t=" <> MediaTokens.issue({:trickplay, file.id}, conn.assigns.current_scope.user.id),
          else: ""

      json(conn, %{
        width: layout.width,
        height: layout.height,
        tileColumns: layout.columns,
        tileRows: layout.rows,
        thumbnailCount: layout.thumbnail_count,
        intervalMs: layout.interval_ms,
        sheets:
          for(
            n <- 0..(Trickplay.sheets(layout) - 1)//1,
            do: ~p"/api/v1/files/#{file.id}/trickplay/#{"#{n}.jpg"}" <> query
          )
      })
    end
  end

  def sheet(conn, %{"fileId" => file_id, "name" => name}) do
    with {:ok, file} <- file(conn, file_id),
         [_, n] <- Regex.run(~r/^(\d{1,6})\.jpg$/, name) || {:error, :not_found},
         path when is_binary(path) <-
           Trickplay.sheet(file, String.to_integer(n)) || {:error, :not_found} do
      conn
      |> put_resp_content_type("image/jpeg")
      # Changes only when the file does, and then its sheets are made afresh under a new name.
      |> put_resp_header("cache-control", "private, max-age=86400")
      |> send_file(200, path)
    end
  end

  defp file(conn, param) do
    with id when is_integer(id) <- ThaliaWeb.MediaHelpers.parse_id(param) || {:error, :not_found},
         %Media.MediaFile{} = file <- Media.get_file(conn.assigns.current_scope, id) do
      {:ok, file}
    end
  end
end

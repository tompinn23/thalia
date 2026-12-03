defmodule ThaliaWeb.API.ChapterController do
  @moduledoc """
  A file's chapters and their pictures (`Thalia.ChapterImages`):

    * `GET /api/v1/files/:fileId/chapters` (`getChapters`): the chapters, in order. The first
      request queues the pictures (`Thalia.ChapterImages.Queue`), so until they're made every
      `image` is null; one that can't be made stays null. With `?mediaTokens=true` the picture
      URLs carry a media token (`?t=`, `Thalia.MediaTokens`).
    * `GET /api/v1/files/:fileId/chapters/:name` (`getChapterImage`): one picture, `<n>.jpg`,
      only once made: until then, 404.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.{ChapterImages, Media, MediaTokens}

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  def index(conn, %{"fileId" => file_id} = params) do
    with {:ok, file} <- file(conn, file_id) do
      :ok = ChapterImages.Queue.ensure(file)
      ready = ChapterImages.ready?(file)

      query =
        if ready and params["mediaTokens"] == "true",
          do:
            "?t=" <> MediaTokens.issue({:chapters, file.id}, conn.assigns.current_scope.user.id),
          else: ""

      chapters =
        for {index, chapter} <- ChapterImages.chapters(file) do
          %{
            index: index,
            title: chapter.title,
            startMs: chapter.start_ms,
            endMs: chapter.end_ms,
            image:
              if(ready and ChapterImages.image(file, index),
                do: ~p"/api/v1/files/#{file.id}/chapters/#{"#{index}.jpg"}" <> query
              )
          }
        end

      json(conn, %{imageWidth: ChapterImages.width(), chapters: chapters})
    end
  end

  def image(conn, %{"fileId" => file_id, "name" => name}) do
    with {:ok, file} <- file(conn, file_id),
         [_, n] <- Regex.run(~r/\A(\d{1,6})\.jpg\z/, name) || {:error, :not_found},
         path when is_binary(path) <-
           ChapterImages.image(file, String.to_integer(n)) || {:error, :not_found} do
      conn
      |> put_resp_content_type("image/jpeg")
      # Changes only when the file does, and then they're made afresh under a new name.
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

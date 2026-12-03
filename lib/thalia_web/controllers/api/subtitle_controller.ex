defmodule ThaliaWeb.API.SubtitleController do
  @moduledoc """
  A file's text subtitles and fonts (`Thalia.Subtitles`):

    * `GET /api/v1/files/:fileId/subtitles/:name` (`getSubtitle`): `<streamIndex>.srt`, `.ass`
      or `.vtt`, the stream index as the file's streams list it, embedded streams and subtitle
      files beside it alike. A picture format is 422: it can only be burned in.
    * `GET /api/v1/files/:fileId/fonts/:streamIndex` (`getFont`): a font attachment, for the
      file's ASS subtitles.

  The first request for a file's subtitles reads the whole file, so it can take a while.
  The playback response's URLs carry a media token (`?t=`, `Thalia.MediaTokens`), for players
  that can't send an `Authorization` header.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.{Media, Subtitles}
  alias ThaliaWeb.MediaHelpers

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  def show(conn, %{"fileId" => file_id, "name" => name}) do
    scope = conn.assigns.current_scope

    with id when is_integer(id) <- MediaHelpers.parse_id(file_id) || {:error, :not_found},
         [_, index, extension] <-
           Regex.run(~r/\A(\d{1,5})\.([a-z]+)\z/, name) || {:error, :not_found},
         {:ok, format} <- format(extension),
         {:ok, source} <- Media.subtitle_source(scope, id, String.to_integer(index)),
         {:ok, path} <- subtitle(source, format) do
      conn
      |> put_resp_content_type(Subtitles.content_type(format), nil)
      # Changes only when the file does, and then its cache entry (and stream list) with it.
      |> put_resp_header("cache-control", "private, max-age=86400")
      |> send_file(200, path)
    end
  end

  def font(conn, %{"fileId" => file_id, "streamIndex" => index}) do
    with id when is_integer(id) <- MediaHelpers.parse_id(file_id) || {:error, :not_found},
         {:ok, index} <- stream_index(index),
         %Media.MediaFile{} = file <- Media.get_file(conn.assigns.current_scope, id),
         {:ok, path} <- Subtitles.font(file, index) do
      conn
      |> put_resp_content_type(Map.fetch!(Subtitles.fonts(file), index), nil)
      |> put_resp_header("cache-control", "private, max-age=86400")
      |> send_file(200, path)
    end
  end

  defp format(extension) do
    case Subtitles.format_of_extension(extension) do
      nil -> {:error, :not_found}
      format -> {:ok, format}
    end
  end

  defp stream_index(param) do
    case Integer.parse(param) do
      {index, ""} when index >= 0 -> {:ok, index}
      _not_an_index -> {:error, :not_found}
    end
  end

  defp subtitle(source, format) do
    case Subtitles.subtitle(source.file, source.stream, source.sidecar, format) do
      {:error, :image_subtitle} ->
        {:error,
         {:unavailable,
          "Subtitle #{source.stream.stream_index} (#{source.stream.codec}) is pictures; it can only be burned into the video"}}

      result ->
        result
    end
  end
end

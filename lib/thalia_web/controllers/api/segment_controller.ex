defmodule ThaliaWeb.API.SegmentController do
  @moduledoc """
  `GET /api/v1/files/:fileId/segments` (`getSegments`): a file's intro, credits and recap
  (`Thalia.Segments`), by start.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Media
  alias Thalia.Segments

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  def index(conn, %{"fileId" => file_id}) do
    scope = conn.assigns.current_scope

    with id when is_integer(id) <-
           ThaliaWeb.MediaHelpers.parse_id(file_id) || {:error, :not_found},
         %Media.MediaFile{} = file <- Media.get_file(scope, id) do
      json(
        conn,
        for(
          s <- Segments.list_for_file(scope, file.id),
          do: %{type: s.type, startMs: s.start_ms, endMs: s.end_ms}
        )
      )
    end
  end
end

defmodule ThaliaWeb.API.TaskController do
  @moduledoc """
  What the server is doing in the background (`library:manage`, `Thalia.Tasks`):

    * `GET /api/v1/tasks` (`getTasks`): a snapshot, with thalia's metadata refreshes added
    * `DELETE /api/v1/trickplay/queue` (`clearTrickplayQueue`): the waiting files; the ones
      being made carry on
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Tasks

  plug :require_scope, "library:manage"

  def index(conn, _params),
    do: render(conn, :index, tasks: Tasks.overview(conn.assigns.current_scope))

  def clear_trickplay(conn, _params),
    do: render(conn, :dropped, dropped: Tasks.clear_trickplay_queue(conn.assigns.current_scope))
end

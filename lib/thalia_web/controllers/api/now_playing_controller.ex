defmodule ThaliaWeb.API.NowPlayingController do
  @moduledoc """
  `GET /api/v1/now-playing` (`getNowPlaying`, admins): who is playing what
  (`Thalia.Server.now_playing/1`), as the spec's `NowPlaying`.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_admin: 2]
  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Server
  alias Thalia.Server.Playing
  alias ThaliaWeb.API.ItemJSON

  plug :require_admin

  def index(conn, _params) do
    json(conn, %{items: Enum.map(Server.now_playing(conn.assigns.current_scope), &playing/1)})
  end

  defp playing(%Playing{} = p) do
    %{
      id: p.id,
      userId: p.user_id,
      username: p.username,
      item: ItemJSON.data(p.item),
      showTitle: p.show_title,
      fileId: p.file_id,
      device: p.device,
      method: upcase_enum(p.method),
      reasons: p.reasons,
      session: p.session,
      state: enum(p.state),
      startedAt: datetime(p.started_at),
      lastSeenAt: datetime(p.last_seen_at),
      positionMs: p.position_ms,
      video: p.video,
      audio: p.audio,
      subtitle: upcase_enum(p.subtitle)
    }
  end
end

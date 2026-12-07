defmodule ThaliaWeb.API.WatchController do
  @moduledoc """
  Watch state (`playback`), each answering with the item and its new `watch`:

    * `PUT /api/v1/items/:itemId/progress` (`reportProgress`): `{"positionMs": n}`, where the
      player is, and `"playedAt"` when it was there, for an app reporting offline playing
      late; see `Thalia.Media.report_progress/4`
    * `PUT /api/v1/items/:itemId/played` (`markPlayed`) and `DELETE` (`markUnplayed`): a movie
      or episode, or every episode of a show or season
  """
  use ThaliaWeb, :controller

  import Ecto.Changeset
  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Media
  alias ThaliaWeb.API.{ItemJSON, Params}

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"
  plug :put_view, json: ItemJSON

  def progress(conn, %{"itemId" => item_id} = params) do
    with {:ok, id} <- Params.id(item_id),
         {:ok, report} <- report(params),
         {:ok, item} <-
           Media.report_progress(
             conn.assigns.current_scope,
             id,
             report.positionMs,
             played_at: report[:playedAt]
           ) do
      render(conn, :show, item: item)
    end
  end

  def played(conn, %{"itemId" => item_id}), do: set_watched(conn, item_id, true)
  def unplayed(conn, %{"itemId" => item_id}), do: set_watched(conn, item_id, false)

  defp set_watched(conn, item_id, watched?) do
    with {:ok, id} <- Params.id(item_id),
         {:ok, item} <- Media.set_watched(conn.assigns.current_scope, id, watched?) do
      render(conn, :show, item: item)
    end
  end

  # The spec's ProgressReport.
  defp report(params) do
    {%{}, %{positionMs: :integer, playedAt: :utc_datetime}}
    |> cast(params, [:positionMs, :playedAt])
    |> validate_required([:positionMs])
    |> validate_number(:positionMs, greater_than_or_equal_to: 0)
    |> apply_action(:validate)
  end
end

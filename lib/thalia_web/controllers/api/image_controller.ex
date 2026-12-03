defmodule ThaliaWeb.API.ImageController do
  @moduledoc """
  `GET /api/v1/items/:itemId/images/:kind` (`getItemImage`, `library:read`): an item's artwork,
  as the web UI's `ThaliaWeb.ImageController` sends it, scaled down to fit `maxWidth` and/or
  `maxHeight` when given.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.ImageResizer
  alias ThaliaWeb.API.Params

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "library:read"

  def show(conn, %{"itemId" => item_id, "kind" => kind} = params) do
    with {:ok, id} <- Params.id(item_id),
         {:ok, width} <- bound("maxWidth", params["maxWidth"]),
         {:ok, height} <- bound("maxHeight", params["maxHeight"]) do
      ThaliaWeb.ImageController.artwork(conn, id, kind, {width, height})
    end
  end

  defp bound(name, param) do
    case ThaliaWeb.ImageController.width(param) do
      {:ok, bound} ->
        {:ok, bound}

      {:error, :bad_width} ->
        {:error,
         {:bad_request, "#{name} must be a whole number from 1 to #{ImageResizer.max_width()}"}}
    end
  end
end

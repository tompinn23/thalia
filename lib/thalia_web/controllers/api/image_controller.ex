defmodule ThaliaWeb.API.ImageController do
  @moduledoc """
  `GET /api/v1/items/:itemId/images/:kind` (`getItemImage`, `library:read`): an item's artwork,
  and `GET /api/v1/items/:itemId/people/:index/image` (`getPersonImage`): the headshot of
  someone in its cast or crew. Sent as the web UI's `ThaliaWeb.ImageController` sends
  artwork, scaled down to fit `maxWidth` and/or `maxHeight` when given.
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

  def person(conn, %{"itemId" => item_id, "index" => index} = params) do
    with {:ok, id} <- Params.id(item_id),
         {:ok, index} <- index(index),
         {:ok, width} <- bound("maxWidth", params["maxWidth"]),
         {:ok, height} <- bound("maxHeight", params["maxHeight"]) do
      ThaliaWeb.ImageController.person_image(conn, id, index, {width, height})
    end
  end

  defp index(param) do
    case Integer.parse(param) do
      {index, ""} when index >= 0 -> {:ok, index}
      _ -> {:error, {:bad_request, "index must be a whole number from 0"}}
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

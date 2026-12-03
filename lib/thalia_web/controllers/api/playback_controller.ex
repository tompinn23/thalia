defmodule ThaliaWeb.API.PlaybackController do
  @moduledoc """
  `POST /api/v1/items/:itemId/playback` (`startPlayback`): how to play a movie
  or episode on the device that asks, and from where (`Thalia.Media.start_playback/3`).
  An item nothing on the device can play is 422, with the reasons.

  The body is the spec's camelCase `PlaybackRequest`.
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_scope: 2]

  alias Thalia.Media
  alias Thalia.Media.PlaybackRequest

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_scope, "playback"

  def start(conn, %{"itemId" => item_id} = params) do
    with id when is_integer(id) <-
           ThaliaWeb.MediaHelpers.parse_id(item_id) || {:error, :not_found},
         {:ok, request} <- params |> request_params() |> PlaybackRequest.new(),
         {:ok, playback} <- Media.start_playback(conn.assigns.current_scope, id, request) do
      status = if playback.method == :unplayable, do: :unprocessable_entity, else: :ok
      conn |> put_status(status) |> render(:show, playback: playback)
    end
  end

  # The spec's camelCase names as PlaybackRequest's; codec limits keep theirs.
  defp request_params(params) do
    params
    |> rename(%{
      "fileId" => "file_id",
      "audioStream" => "audio_stream",
      "subtitleStream" => "subtitle_stream",
      "startMs" => "start_ms",
      "maxBitrate" => "max_bitrate",
      "mediaTokens" => "media_tokens"
    })
    |> update_map("device", fn device ->
      device
      |> rename(%{"directPlay" => "direct_play"})
      |> update_map("subtitles", &rename(&1, %{"burnText" => "burn_text"}))
    end)
  end

  defp rename(map, names),
    do: Map.new(map, fn {key, value} -> {Map.get(names, key, key), value} end)

  # Applies `fun` to `key`'s value when it's a map; anything else is left for
  # PlaybackRequest to refuse.
  defp update_map(map, key, fun) do
    case map do
      %{^key => %{} = value} -> Map.put(map, key, fun.(value))
      _other -> map
    end
  end
end

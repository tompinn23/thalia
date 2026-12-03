defmodule Thalia.Media.PlaybackRequest do
  @moduledoc """
  Asking how to play an item: the API's `PlaybackRequest`. Everything but
  `device` is optional; the server picks the file and tracks when they're left
  out.

      {:ok, request} = PlaybackRequest.new(%{"device" => %{"codecs" => %{"h264" => %{}}}})

    * `file_id` - which version, default the one needing the least work
    * `audio_stream` - a stream index; default from the user's preferences
    * `subtitle_stream` - a stream index, or -1 for none; default from preferences
    * `start_ms` - where to start (a transcode starts there)
    * `max_bitrate` - bits/s the connection allows right now
    * `media_tokens` - whether the answer's URLs carry a media token (`?t=`, see
      `Thalia.MediaTokens`): true, unless the client authenticates every request itself
  """
  use Ecto.Schema
  import Ecto.Changeset

  alias Thalia.Media.Device

  @type t :: %__MODULE__{
          file_id: integer() | nil,
          audio_stream: integer() | nil,
          subtitle_stream: integer() | nil,
          start_ms: non_neg_integer() | nil,
          max_bitrate: pos_integer() | nil,
          media_tokens: boolean(),
          device: Device.t()
        }

  @primary_key false
  embedded_schema do
    field :file_id, :integer
    field :audio_stream, :integer
    field :subtitle_stream, :integer
    field :start_ms, :integer
    field :max_bitrate, :integer
    field :media_tokens, :boolean, default: true
    embeds_one :device, Device
  end

  @doc "Casts and validates params (snake_case keys) into a request."
  @spec new(map()) :: {:ok, t()} | {:error, Ecto.Changeset.t()}
  def new(params) do
    %__MODULE__{}
    |> cast(params, [
      :file_id,
      :audio_stream,
      :subtitle_stream,
      :start_ms,
      :max_bitrate,
      :media_tokens
    ])
    |> cast_embed(:device, required: true)
    |> validate_number(:start_ms, greater_than_or_equal_to: 0)
    |> validate_number(:max_bitrate, greater_than: 0)
    |> validate_number(:subtitle_stream, greater_than_or_equal_to: -1)
    |> apply_action(:insert)
  end
end

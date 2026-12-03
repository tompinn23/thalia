defmodule Thalia.Media.MediaStream do
  @moduledoc """
  One stream of a file: enough for badges (4K, HDR, 5.1, subtitle languages)
  and for deciding how to play it. Fields that don't apply to the stream's type
  are nil. Renders as the API's `MediaStream` schema. Stored inside its
  `Thalia.Media.MediaFile` (`embeds_many`), not in a table of its own.
  """

  use Ecto.Schema

  @type stream_type :: :video | :audio | :subtitle | :data | :attachment | :unknown
  @type dynamic_range ::
          :sdr
          | :hdr10
          | :hlg
          | :dolby_vision
          | :dolby_vision_hdr10
          | :dolby_vision_hlg
          | :dolby_vision_sdr

  @type t :: %__MODULE__{
          stream_index: non_neg_integer(),
          type: stream_type(),
          codec: String.t() | nil,
          profile: String.t() | nil,
          language: String.t() | nil,
          title: String.t() | nil,
          default: boolean(),
          forced: boolean(),
          attached_pic: boolean(),
          external: boolean(),
          bit_rate: non_neg_integer() | nil,
          width: pos_integer() | nil,
          height: pos_integer() | nil,
          frame_rate: float() | nil,
          dynamic_range: dynamic_range() | nil,
          bit_depth: pos_integer() | nil,
          level: integer() | nil,
          field_order: :progressive | :tt | :bb | :tb | :bt | nil,
          channels: pos_integer() | nil,
          channel_layout: String.t() | nil,
          sample_rate: pos_integer() | nil,
          complexity: :plain | :styled | :typeset | nil
        }

  # codec: FFmpeg's name (h264, hevc, eac3, subrip, webvtt ...). language: ISO 639-2 as tagged.
  # attached_pic: cover art stored as a one-picture "video" stream, not playable video.
  # external: a subtitle file next to the media rather than a stream inside it.
  # level: FFmpeg's raw codec level (H.264 x10, HEVC x30).
  # complexity: text subtitles, how demanding they are to draw (ASS/SSA only are measured).
  @primary_key false
  embedded_schema do
    field :stream_index, :integer, default: 0

    field :type, Ecto.Enum,
      values: [:video, :audio, :subtitle, :data, :attachment, :unknown],
      default: :unknown

    field :codec, :string
    field :profile, :string
    field :language, :string
    field :title, :string
    field :default, :boolean, default: false
    field :forced, :boolean, default: false
    field :attached_pic, :boolean, default: false
    field :external, :boolean, default: false
    field :bit_rate, :integer
    field :width, :integer
    field :height, :integer
    field :frame_rate, :float

    field :dynamic_range, Ecto.Enum,
      values: [
        :sdr,
        :hdr10,
        :hlg,
        :dolby_vision,
        :dolby_vision_hdr10,
        :dolby_vision_hlg,
        :dolby_vision_sdr
      ]

    field :bit_depth, :integer
    field :level, :integer
    field :field_order, Ecto.Enum, values: [:progressive, :tt, :bb, :tb, :bt]
    field :channels, :integer
    field :channel_layout, :string
    field :sample_rate, :integer
    field :complexity, Ecto.Enum, values: [:plain, :styled, :typeset]
  end

  @doc "The main video: the default video stream that isn't cover art, else the first such; nil for none."
  @spec main_video([t()]) :: t() | nil
  def main_video(streams) do
    videos = Enum.filter(streams, &(&1.type == :video and not &1.attached_pic))
    Enum.find(videos, & &1.default) || List.first(videos)
  end
end

defmodule Thalia.Media.MediaStream do
  @moduledoc """
  One stream of a file: enough for badges (4K, HDR, 5.1, subtitle languages)
  and for deciding how to play it. Fields that don't apply to the stream's type
  are nil. Renders as the API's `MediaStream` schema.
  """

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
  defstruct stream_index: 0,
            type: :unknown,
            codec: nil,
            profile: nil,
            language: nil,
            title: nil,
            default: false,
            forced: false,
            attached_pic: false,
            external: false,
            bit_rate: nil,
            width: nil,
            height: nil,
            frame_rate: nil,
            dynamic_range: nil,
            bit_depth: nil,
            level: nil,
            field_order: nil,
            channels: nil,
            channel_layout: nil,
            sample_rate: nil,
            complexity: nil
end

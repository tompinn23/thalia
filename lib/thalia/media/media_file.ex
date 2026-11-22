defmodule Thalia.Media.MediaFile do
  @moduledoc """
  A video file on disk and what ffprobe found in it. A movie or episode can
  have several (different versions of the same thing).

  `streams` is a list of maps, one per stream ffprobe reports:

      %{
        index: 0,
        type: :video | :audio | :subtitle | :data | :attachment,
        codec: "hevc",
        language: "eng",
        title: nil,
        default?: true,
        forced?: false,
        attached_pic?: false,
        width: 1920,
        height: 1080,
        dynamic_range: "HDR10",
        channels: 6,
        channel_layout: "5.1"
      }
  """

  @type stream :: %{
          required(:index) => non_neg_integer(),
          required(:type) => :video | :audio | :subtitle | :data | :attachment,
          optional(atom()) => term()
        }

  @type t :: %__MODULE__{
          id: integer(),
          item_id: integer(),
          path: String.t(),
          size_bytes: non_neg_integer(),
          container: String.t() | nil,
          duration_ms: non_neg_integer() | nil,
          streams: [stream()]
        }

  defstruct id: nil,
            item_id: nil,
            path: "",
            size_bytes: 0,
            container: nil,
            duration_ms: nil,
            streams: []
end

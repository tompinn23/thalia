defmodule Thalia.Media.SubtitleTrack do
  @moduledoc """
  The subtitle chosen for a playback, and how it reaches the device: the API's
  `SubtitleTrack`.

    * `:external` - load `url` beside the video, in a format the device listed
    * `:convert` - the same, converted from a text format it didn't list
    * `:burn` - painted into the video (forces a transcode)
    * `:none` - can't be shown on this device

  `fonts` are URLs of fonts an ASS track's file carries, for the renderer.
  """

  @type t :: %__MODULE__{
          stream_index: non_neg_integer(),
          delivery: :external | :convert | :burn | :none,
          format: :srt | :ass | :vtt | nil,
          url: String.t() | nil,
          fonts: [String.t()]
        }

  defstruct stream_index: 0, delivery: :none, format: nil, url: nil, fonts: []
end

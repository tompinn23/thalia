defmodule Thalia.Media.Playback do
  @moduledoc """
  How an item will play on a device: the API's `PlaybackResponse`.

    * `:direct` - `url` is the file as stored
    * `:remux` - the same video in HLS (only the audio converted, if that)
    * `:transcode` - the video re-encoded, in HLS
    * `:unplayable` - nothing the device can play; `reasons` says why and `url` is nil

  For `:remux` and `:transcode`, `url` is the HLS master playlist and `session`
  identifies the ffmpeg session (ending it stops the transcode).
  """

  alias Thalia.Media.SubtitleTrack

  @type t :: %__MODULE__{
          method: :direct | :remux | :transcode | :unplayable,
          file_id: integer() | nil,
          url: String.t() | nil,
          session: String.t() | nil,
          audio_stream: integer() | nil,
          subtitle: SubtitleTrack.t() | nil,
          reasons: [String.t()]
        }

  # audio_stream: the audio track that plays (asked for, or from preferences); nil without audio.
  # subtitle: the subtitle shown, and how it gets there; nil for none.
  # reasons: why it isn't direct play, cheapest problem first; [] for direct play.
  defstruct method: :unplayable,
            file_id: nil,
            url: nil,
            session: nil,
            audio_stream: nil,
            subtitle: nil,
            reasons: []
end

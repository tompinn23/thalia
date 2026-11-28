defmodule Thalia.Downloads.Profile do
  @moduledoc """
  A size a download can be made in. Renders as the API's `DownloadProfile`.
  The video is scaled down to fit `max_width` x `max_height`, never up.
  """

  @type t :: %__MODULE__{
          id: :high | :medium | :low,
          label: String.t(),
          max_width: pos_integer(),
          max_height: pos_integer(),
          video_bitrate: pos_integer(),
          audio_bitrate: pos_integer(),
          bytes_per_hour: pos_integer()
        }

  # label: what to call it ("1080p"). bitrates are caps, in bits/s.
  # bytes_per_hour: about how big an hour of it is, at most.
  defstruct id: :medium,
            label: "",
            max_width: 0,
            max_height: 0,
            video_bitrate: 0,
            audio_bitrate: 0,
            bytes_per_hour: 0
end

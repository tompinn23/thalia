defmodule Thalia.Playback.Subtitle do
  @moduledoc """
  The subtitle of a `Thalia.Playback.Decision`, and how it reaches the device.

    * `:external` - served as its own file in its own format; the device renders it
    * `:convert` - a text subtitle converted to `codec`, a format the device renders
    * `:burn` - painted into the video, which is transcoded for it
    * `:none` - can't be shown on this device; the video plays without it

  `codec` is the FFmpeg name of what the device gets; nil for `:burn` and `:none`.
  """

  @type t :: %__MODULE__{
          stream_index: non_neg_integer(),
          delivery: :external | :convert | :burn | :none,
          codec: String.t() | nil
        }

  @enforce_keys [:stream_index, :delivery]
  defstruct [:stream_index, :delivery, codec: nil]
end

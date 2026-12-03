defmodule Thalia.Playback.Track do
  @moduledoc """
  A video or audio track of a `Thalia.Playback.Decision`, as the device receives it.

    * `codec` - what the device gets: the stream's own codec when copied, the
      target when encoded
    * `target` - for an encoded track, the device's limits on what the server
      encodes: its `Thalia.Media.Device` codec limits less those that only matter
      for deciding (profiles, frame rate, interlacing, sample rate). Nil when copied.
  """

  alias Thalia.Media.Device

  @type t :: %__MODULE__{
          stream_index: non_neg_integer(),
          codec: String.t(),
          copy: boolean(),
          target: Device.codec_limits() | nil
        }

  @enforce_keys [:stream_index, :codec, :copy]
  defstruct [:stream_index, :codec, :copy, target: nil]
end

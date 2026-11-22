defmodule Thalia.Media.MediaFile do
  @moduledoc """
  A video file found by a scan, and what probing it found. A movie or episode
  can have several (different versions of the same thing). Renders as the API's
  `MediaFile` schema.
  """

  alias Thalia.Media.MediaStream

  @type t :: %__MODULE__{
          id: integer(),
          library_id: integer(),
          path: String.t(),
          size_bytes: non_neg_integer(),
          mtime: DateTime.t() | nil,
          container: String.t() | nil,
          duration_ms: non_neg_integer() | nil,
          bit_rate: non_neg_integer() | nil,
          probe_error: String.t() | nil,
          probed_at: DateTime.t() | nil,
          added_at: DateTime.t() | nil,
          updated_at: DateTime.t() | nil,
          streams: [MediaStream.t()]
        }

  # path: absolute, on the server. mtime: the file's modification time when probed.
  # container: FFmpeg demuxer name(s), e.g. "matroska,webm".
  # bit_rate: overall, bits/s. probe_error: why it couldn't be probed (such files aren't linked to items).
  defstruct id: nil,
            library_id: nil,
            path: "",
            size_bytes: 0,
            mtime: nil,
            container: nil,
            duration_ms: nil,
            bit_rate: nil,
            probe_error: nil,
            probed_at: nil,
            added_at: nil,
            updated_at: nil,
            streams: []
end

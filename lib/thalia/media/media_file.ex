defmodule Thalia.Media.MediaFile do
  @moduledoc """
  A video or audio file found by a scan, and what probing it found. A movie or episode
  can have several (different versions of the same thing). Renders as the API's
  `MediaFile` schema.
  """

  use Ecto.Schema

  alias Thalia.Media.{Chapter, Library, MediaStream}

  @type t :: %__MODULE__{
          id: integer(),
          library_id: integer(),
          path: String.t(),
          size_bytes: non_neg_integer(),
          mtime: DateTime.t(),
          container: String.t() | nil,
          duration_ms: non_neg_integer() | nil,
          bit_rate: non_neg_integer() | nil,
          probe_error: String.t() | nil,
          probe_version: non_neg_integer() | nil,
          probed_at: DateTime.t() | nil,
          added_at: DateTime.t() | nil,
          updated_at: DateTime.t() | nil,
          streams: [MediaStream.t()],
          chapters: [Chapter.t()],
          tags: %{String.t() => String.t()}
        }

  # path: absolute, on the server. mtime: the file's modification time when probed.
  # container: FFmpeg demuxer name(s), e.g. "matroska,webm".
  # bit_rate: overall, bits/s. probe_error: why it couldn't be probed (such files aren't linked to items).
  # probe_version: the prober that read it; files read by an older one are probed again.
  # tags: the container's metadata ("title", "album", "artist", "track" ...), names in lower case.
  schema "media_files" do
    belongs_to :library, Library
    field :path, :string
    field :size_bytes, :integer
    field :mtime, :utc_datetime
    field :container, :string
    field :duration_ms, :integer
    field :bit_rate, :integer
    field :probe_error, :string
    field :probe_version, :integer
    field :probed_at, :utc_datetime
    field :tags, :map, default: %{}

    embeds_many :streams, MediaStream, on_replace: :delete
    embeds_many :chapters, Chapter, on_replace: :delete

    timestamps(type: :utc_datetime, inserted_at: :added_at)
  end
end

defmodule Thalia.Media.FileKeyframes do
  @moduledoc """
  Where a stream's keyframes are, as read from the file, and the file's size and modified time
  when they were read: they hold only while those still match. See `Thalia.Keyframes`.

  `source` is where they were read from:

    * `:index` - the container's index (`Thalia.Probe.index_keyframes/2`): fast, but only the
      muxer's list, so a remux checks it against what ffmpeg cuts.
    * `:packets` - every packet of the stream (`Thalia.Probe.keyframes/2`): what ffmpeg cuts at.
    * `:bad_index` - read from the index, which a remux found doesn't match the packets: to be
      read again from the packets.
  """

  use Ecto.Schema

  alias Thalia.Media.MediaFile

  @type t :: %__MODULE__{
          file_id: integer(),
          stream_index: non_neg_integer(),
          size_bytes: non_neg_integer(),
          mtime: DateTime.t(),
          keyframes_ms: [non_neg_integer()],
          source: :index | :packets | :bad_index
        }

  # keyframes_ms: in ms of file time, ascending.
  @primary_key false
  schema "file_keyframes" do
    belongs_to :file, MediaFile, primary_key: true
    field :stream_index, :integer, primary_key: true
    field :size_bytes, :integer
    field :mtime, :utc_datetime
    field :keyframes_ms, {:array, :integer}
    field :source, Ecto.Enum, values: [:index, :packets, :bad_index]
  end
end

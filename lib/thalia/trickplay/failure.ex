defmodule Thalia.Trickplay.Failure do
  @moduledoc """
  A file ffmpeg could not make trickplay thumbnails for, kept across restarts: a file that
  failed hasn't changed because the server restarted. A failure is of the file as it was
  (`size_bytes` and `mtime`); once the file changes it no longer counts.
  """

  use Ecto.Schema

  alias Thalia.Media.MediaFile

  @type t :: %__MODULE__{
          file_id: integer(),
          size_bytes: non_neg_integer(),
          mtime: DateTime.t(),
          message: String.t(),
          failed_at: DateTime.t()
        }

  @primary_key false
  schema "trickplay_failures" do
    belongs_to :file, MediaFile, primary_key: true
    field :size_bytes, :integer
    field :mtime, :utc_datetime
    field :message, :string
    field :failed_at, :utc_datetime
  end
end

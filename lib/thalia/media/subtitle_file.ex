defmodule Thalia.Media.SubtitleFile do
  @moduledoc """
  A subtitle file beside a video (a sidecar), paired with it by `Thalia.Scanner.Sidecars`,
  with what its name says. Written by every scan; goes with its media file.
  """

  use Ecto.Schema

  alias Thalia.Media.MediaFile

  @type t :: %__MODULE__{
          id: integer(),
          file_id: integer(),
          path: String.t(),
          size_bytes: non_neg_integer(),
          mtime: DateTime.t(),
          codec: String.t(),
          language: String.t() | nil,
          title: String.t() | nil,
          default: boolean(),
          forced: boolean()
        }

  # path: absolute, on the server. codec: FFmpeg's name ("subrip", "ass", "ssa", "webvtt").
  # language: ISO 639-2/B, as Matroska tracks carry. title: the rest of the name ("SDH",
  # "Director's Commentary"). default/forced: the name said so.
  schema "subtitle_files" do
    belongs_to :file, MediaFile
    field :path, :string
    field :size_bytes, :integer
    field :mtime, :utc_datetime
    field :codec, :string
    field :language, :string
    field :title, :string
    field :default, :boolean
    field :forced, :boolean
  end
end

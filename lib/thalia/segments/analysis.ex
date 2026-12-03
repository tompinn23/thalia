defmodule Thalia.Segments.Analysis do
  @moduledoc """
  That a file has been looked through for segments, as it was then (`size_bytes`, `mtime`) and
  by which `version` of `Thalia.Segments.Detector`: a changed file, or one looked through by an
  older version, is looked through again.
  """

  use Ecto.Schema

  alias Thalia.Media.MediaFile

  @type t :: %__MODULE__{
          file_id: integer(),
          size_bytes: non_neg_integer(),
          mtime: DateTime.t(),
          version: pos_integer(),
          analyzed_at: DateTime.t()
        }

  @primary_key false
  schema "segment_analysis" do
    belongs_to :file, MediaFile, primary_key: true
    field :size_bytes, :integer
    field :mtime, :utc_datetime
    field :version, :integer
    field :analyzed_at, :utc_datetime
  end
end

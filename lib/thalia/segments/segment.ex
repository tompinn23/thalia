defmodule Thalia.Segments.Segment do
  @moduledoc """
  An intro, credits or recap of a file, where a player shows a skip button. At most one of each
  type per file. `source` says how it was found, `confidence` (0 to 1) how sure that is: a
  later finding replaces it only if it's as sure, and a `:manual` one is never replaced.
  """

  use Ecto.Schema

  alias Thalia.Media.MediaFile

  @type type :: :intro | :credits | :recap
  @type source :: :chapter | :fingerprint | :manual

  @type t :: %__MODULE__{
          id: integer(),
          file_id: integer(),
          type: type(),
          start_ms: non_neg_integer(),
          end_ms: non_neg_integer(),
          source: source(),
          confidence: float(),
          created_at: DateTime.t()
        }

  schema "media_segments" do
    belongs_to :file, MediaFile
    field :type, Ecto.Enum, values: [:intro, :credits, :recap]
    field :start_ms, :integer
    field :end_ms, :integer
    field :source, Ecto.Enum, values: [:chapter, :fingerprint, :manual]
    field :confidence, :float
    field :created_at, :utc_datetime
  end
end

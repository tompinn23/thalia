defmodule Thalia.Media.Chapter do
  @moduledoc """
  A chapter of a file, as its container marks it. Stored inside its `Thalia.Media.MediaFile`
  (`embeds_many`), not in a table of its own.
  """

  use Ecto.Schema

  @type t :: %__MODULE__{
          start_ms: non_neg_integer(),
          end_ms: non_neg_integer(),
          title: String.t() | nil
        }

  @primary_key false
  embedded_schema do
    field :start_ms, :integer
    field :end_ms, :integer
    field :title, :string
  end
end

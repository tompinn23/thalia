defmodule Thalia.Media.Device.DirectPlayOption do
  @moduledoc """
  A container the device opens as a plain file, with the codecs it plays
  inside it: the API's `DirectPlayOption`. Support depends on the pair: a
  browser plays h264 in mp4 but not in mkv.
  """
  use Ecto.Schema
  import Ecto.Changeset

  @type t :: %__MODULE__{
          container: :mkv | :mp4 | :webm | :mov | :ts | :avi,
          codecs: [String.t()]
        }

  @primary_key false
  embedded_schema do
    field :container, Ecto.Enum, values: [:mkv, :mp4, :webm, :mov, :ts, :avi]
    field :codecs, {:array, :string}
  end

  def changeset(option, attrs) do
    option
    |> cast(attrs, [:container, :codecs])
    |> validate_required([:container, :codecs])
  end
end

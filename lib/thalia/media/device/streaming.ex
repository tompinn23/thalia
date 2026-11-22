defmodule Thalia.Media.Device.Streaming do
  @moduledoc """
  What the device takes when the server remuxes or transcodes: the API's
  `Streaming`. `codecs` are in order of preference: a transcode encodes to the
  first one the server can. HEVC needs `:fmp4` segments.
  """
  use Ecto.Schema
  import Ecto.Changeset

  @type t :: %__MODULE__{
          protocol: :hls,
          segments: [:fmp4 | :ts],
          codecs: [String.t()]
        }

  @primary_key false
  embedded_schema do
    field :protocol, Ecto.Enum, values: [:hls]
    field :segments, {:array, Ecto.Enum}, values: [:fmp4, :ts]
    field :codecs, {:array, :string}
  end

  def changeset(streaming, attrs) do
    streaming
    |> cast(attrs, [:protocol, :segments, :codecs])
    |> validate_required([:protocol, :segments, :codecs])
  end
end

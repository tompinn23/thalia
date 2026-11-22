defmodule Thalia.Media.Device.Subtitles do
  @moduledoc """
  What the server may do with subtitles the device can't render itself: the
  API's `Subtitles`.

    * `convert` - convert text subtitles to a format in `Device.codecs`
    * `burn` - paint image subtitles into the video (forces a transcode)
    * `burn_text` - with `burn`, also paint text subtitles at this
      `MediaStream` complexity or above
  """
  use Ecto.Schema
  import Ecto.Changeset

  @type t :: %__MODULE__{
          convert: boolean(),
          burn: boolean(),
          burn_text: :none | :typeset | :styled | :all
        }

  @primary_key false
  embedded_schema do
    field :convert, :boolean, default: false
    field :burn, :boolean, default: false
    field :burn_text, Ecto.Enum, values: [:none, :typeset, :styled, :all], default: :none
  end

  def changeset(subtitles, attrs), do: cast(subtitles, attrs, [:convert, :burn, :burn_text])
end

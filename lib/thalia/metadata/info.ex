defmodule Thalia.Metadata.Info do
  @moduledoc """
  What one provider knows about an item. May be incomplete
  """
  @type t :: %__MODULE__{
          title: String.t() | nil,
          overview: String.t() | nil,
          genres: [String.t()],
          rating: float() | nil,
          air_date: Date.t() | nil,
          network: String.t() | nil,
          ids: %{String.t() => String.t()},
          images: %{String.t() => String.t()}
        }

  defstruct title: nil,
            overview: nil,
            genres: [],
            rating: nil,
            air_date: nil,
            network: nil,
            ids: %{},
            images: %{}

  @doc "This, with every empty field taken from `other`: earlier providers win."
  @spec fill(t(), t()) :: t()
  def fill(info, other) do
    %__MODULE__{
      title: if(blank?(info.title), do: other.title, else: info.title),
      overview: if(blank?(info.overview), do: other.overview, else: info.overview),
      genres: if(info.genres == [], do: other.genres, else: info.genres),
      rating: info.rating || other.rating,
      air_date: info.air_date || other.air_date,
      network: if(blank?(info.network), do: other.network, else: info.network),
      ids: Map.merge(other.ids, info.ids),
      images: Map.merge(other.images, info.images)
    }
  end

  defp blank?(nil), do: true
  defp blank?(text), do: String.trim(text) == ""

  @doc "True when no field holds anything: the provider knew nothing."
  @spec empty?(t()) :: boolean()
  def empty?(info) do
    blank?(info.title) and blank?(info.overview) and blank?(info.network) and info.genres == [] and
      is_nil(info.rating) and is_nil(info.air_date) and info.ids == %{} and
      info.images == %{}
  end
end

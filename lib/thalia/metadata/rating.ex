defmodule Thalia.Metadata.Rating do
  @moduledoc """
  One site's score for an item, as Radarr passes it on. `value` is on the site's own
  scale: 0-10 for IMDb, TMDB and Trakt, 0-100 for Metacritic and Rotten Tomatoes.
  `votes` is nil where the site doesn't count them (Metacritic, Rotten Tomatoes).
  """
  use Ecto.Schema

  @type source :: :imdb | :tmdb | :trakt | :metacritic | :rotten_tomatoes

  @type t :: %__MODULE__{
          source: source(),
          value: float(),
          votes: pos_integer() | nil
        }

  @primary_key false
  embedded_schema do
    field :source, Ecto.Enum, values: [:imdb, :tmdb, :trakt, :metacritic, :rotten_tomatoes]
    field :value, :float
    field :votes, :integer
  end
end

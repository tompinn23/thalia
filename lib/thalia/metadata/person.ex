defmodule Thalia.Metadata.Person do
  @moduledoc """
  Someone in an item's cast or crew, in billing order within each kind.

    * `role` - an actor's character, or a crew member's job as credited ("Screenplay",
      "Novel", "Executive Producer")
    * `image` - a headshot's URL (served by `ThaliaWeb.ImageController.person_image/4`)
    * `tmdb_id` - the person's TMDB id, the same across items
  """
  use Ecto.Schema

  @type kind :: :actor | :director | :writer | :producer | :composer

  @type t :: %__MODULE__{
          name: String.t(),
          kind: kind(),
          role: String.t() | nil,
          image: String.t() | nil,
          tmdb_id: String.t() | nil
        }

  @primary_key false
  embedded_schema do
    field :name, :string
    field :kind, Ecto.Enum, values: [:actor, :director, :writer, :producer, :composer]
    field :role, :string
    field :image, :string
    field :tmdb_id, :string
  end
end

defmodule Thalia.Media.LibraryNaming do
  alias Thalia.Scanner.NamingTemplate
  use Ecto.Schema
  import Ecto.Changeset

  @primary_key false
  embedded_schema do
    field :show_folder, :string
    field :season_folder, :string
    field :episode, :string
    field :movie_folder, :string
    field :movie_file, :string
  end

  @fields [:show_folder, :season_folder, :episode, :movie_folder, :movie_file]

  @required [
    {:show_folder, :title},
    {:season_folder, :season},
    {:episode, :episode},
    {:movie_folder, :title},
    {:movie_file, :title}
  ]

  def changeset(naming, attrs) do
    naming
    |> cast(attrs, @fields)
    |> validate_templates()
  end

  defp validate_templates(changeset) do
    Enum.reduce(@required, changeset, fn {field, required}, acc ->
      validate_change(acc, field, fn field, value ->
        case NamingTemplate.compile(value) do
          {:error, reason} ->
            [{field, reason}]

          {:ok, template} ->
            if NamingTemplate.captures?(template, required),
              do: [],
              else: [{field, "missing #{required} from template"}]
        end
      end)
    end)
  end
end

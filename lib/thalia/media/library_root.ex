defmodule Thalia.Media.LibraryRoot do
  use Ecto.Schema
  import Ecto.Changeset

  @type t :: %__MODULE__{
          id: integer() | nil,
          path: String.t() | nil,
          library_id: integer() | nil,
          inserted_at: DateTime.t() | nil
        }

  schema "library_roots" do
    field :path, :string
    belongs_to :library, Thalia.Media.Library

    timestamps(type: :utc_datetime, updated_at: false)
  end

  def changeset(root, attrs) do
    root
    |> cast(attrs, [:path])
    |> validate_required([:path])
    |> update_change(:path, &Path.expand/1)
    |> validate_change(:path, &validate_readable/2)
    |> unique_constraint(:path)
  end

  defp validate_readable(field, path) do
    case File.ls(path) do
      {:ok, _entries} -> []
      {:error, :enoent} -> [{field, "doesn't exist"}]
      {:error, :enotdir} -> [{field, "isn't a folder"}]
      {:error, :eacces} -> [{field, "can't be read by the server"}]
      {:error, reason} -> [{field, "can't be opened (#{:file.format_error(reason)})"}]
    end
  end
end

defmodule Thalia.Media.Library do
  use Ecto.Schema
  import Ecto.Changeset

  @moduledoc """
  A library: a named set of folders holding movies, TV shows or audiobooks.

  This is a plain struct, not yet an `Ecto.Schema`. When you build the backend
  you will probably turn it into a schema (`use Ecto.Schema`) with a `libraries`
  table, and `roots` into a `has_many` of `library_roots`. The field names here
  are what the templates use, so keep them (or update the templates).
  """

  @type library_type :: :movies | :shows | :audiobooks

  @typedoc "One folder a library is read from, as an absolute path on the server."
  @type root :: %{id: integer(), path: String.t()}

  @typedoc """
  Sonarr/Radarr-style templates tried before the built-in filename patterns.
  Blank templates are nil.
  """
  @type naming :: %{
          show_folder: String.t() | nil,
          season_folder: String.t() | nil,
          episode: String.t() | nil,
          movie_folder: String.t() | nil,
          movie_file: String.t() | nil
        }

  @type t :: %__MODULE__{
          id: integer(),
          name: String.t(),
          type: library_type(),
          roots: [root()],
          naming: naming() | nil,
          scan_interval_minutes: pos_integer() | nil,
          auto_trickplay: boolean(),
          created_at: DateTime.t() | nil
        }

  alias Thalia.Media.{LibraryNaming, LibraryRoot}

  schema "libraries" do
    field :name, :string
    field :type, Ecto.Enum, values: [:movies, :shows, :audiobooks]
    field :scan_interval_minutes, :integer
    field :auto_trickplay, :boolean, default: false

    embeds_one :naming, LibraryNaming, on_replace: :update
    has_many :roots, LibraryRoot

    # Same trick as Thalia.Apps.Client: the column is inserted_at, the struct field is created_at.
    timestamps(type: :utc_datetime, inserted_at: :created_at, inserted_at_source: :inserted_at)
  end

  def changeset(library, attrs) do
    library
    |> cast(attrs, [:name, :type, :scan_interval_minutes, :auto_trickplay])
    |> validate_required([:name, :type])
    |> validate_number(:scan_interval_minutes,
      greater_than_or_equal_to: 5,
      less_than_or_equal_to: 525_600
    )
    |> cast_embed(:naming)
    |> cast_assoc(:roots, required: true)
  end

  @doc "A new name."
  def rename_changeset(library, attrs) do
    library
    |> cast(attrs, [:name])
    |> validate_required([:name])
  end

  @doc "Timed scans and automatic trickplay, replaced as a whole."
  def automation_changeset(library, attrs) do
    library
    |> cast(attrs, [:scan_interval_minutes, :auto_trickplay], empty_values: [])
    |> validate_required([:auto_trickplay])
    |> validate_number(:scan_interval_minutes,
      greater_than_or_equal_to: 5,
      less_than_or_equal_to: 525_600
    )
  end

  @doc "The naming templates, replaced as a whole; nil goes back to the built-in patterns."
  def naming_changeset(library, naming) do
    library
    |> cast(%{naming: naming}, [])
    |> cast_embed(:naming)
  end
end

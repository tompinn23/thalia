defmodule Thalia.Media.Library do
  @moduledoc """
  A library: a named set of folders holding either movies or TV shows.

  This is a plain struct, not yet an `Ecto.Schema`. When you build the backend
  you will probably turn it into a schema (`use Ecto.Schema`) with a `libraries`
  table, and `roots` into a `has_many` of `library_roots`. The field names here
  are what the templates use, so keep them (or update the templates).
  """

  @type library_type :: :movies | :shows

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

  defstruct id: nil,
            name: "",
            type: :movies,
            roots: [],
            naming: nil,
            scan_interval_minutes: nil,
            auto_trickplay: false,
            created_at: nil
end

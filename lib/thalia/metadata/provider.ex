defmodule Thalia.Metadata.Provider do
  @moduledoc """
  One layer of the metadata chain: local .nfo files, a Sonarr or a Radarr. Each is asked
  about one show, season or movie, and answers what it knows: `{:ok, %Info{}}` when it
  knows nothing, `{:error, reason}` when it couldn't be asked (the chain moves on, and
  what was known before is kept).
  """

  alias Thalia.Metadata.Info

  @typedoc "A provider's settings, e.g. `%{url: ..., key: ...}` for a Sonarr; `%{}` for local."
  @type config :: map()

  @typedoc "What is known about a show so far, from its folder name or earlier providers."
  @type show :: %{
          item_id: integer(),
          title: String.t(),
          year: integer() | nil,
          ids: %{String.t() => String.t()},
          dir: String.t() | nil
        }

  @typedoc "A season to look up; `episode_files` maps episode number to its files."
  @type season_ref :: %{
          item_id: integer(),
          number: non_neg_integer(),
          dir: String.t() | nil,
          episode_files: %{non_neg_integer() => [String.t()]}
        }

  @typedoc "What a provider knows about a season and, by number, its episodes."
  @type season :: %{season: Info.t(), episodes: %{non_neg_integer() => Info.t()}}

  @type movie :: %{
          item_id: integer(),
          title: String.t(),
          year: integer() | nil,
          ids: %{String.t() => String.t()},
          dir: String.t() | nil,
          files: [String.t()]
        }

  @callback name() :: String.t()

  @doc """
  Called once per refresh, before any lookup: the config the lookups are given, e.g. with
  everything a Sonarr manages already listed. An error skips the provider for the refresh.
  """
  @callback load(config()) :: {:ok, config()} | {:error, String.t()}

  @callback show(config(), show()) :: {:ok, Info.t()} | {:error, String.t()}
  @callback season(config(), show(), season_ref()) :: {:ok, season()} | {:error, String.t()}
  @callback movie(config(), movie()) :: {:ok, Info.t()} | {:error, String.t()}
end

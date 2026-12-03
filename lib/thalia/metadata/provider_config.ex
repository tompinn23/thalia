defmodule Thalia.Metadata.ProviderConfig do
  @moduledoc """
  One provider in the metadata chain, as the admin set it up: the local NFO reader, or a
  Sonarr or Radarr with its URL and API key. `position` is the chain order (earlier ones
  win); there is exactly one `:local`, made by the migration, which can't be removed.
  """
  use Ecto.Schema
  import Ecto.Changeset

  @type kind :: :local | :sonarr | :radarr

  @type t :: %__MODULE__{
          id: integer(),
          kind: kind(),
          name: String.t(),
          url: String.t() | nil,
          api_key: String.t() | nil,
          position: integer(),
          enabled: boolean()
        }

  schema "metadata_providers" do
    field :kind, Ecto.Enum, values: [:local, :sonarr, :radarr]
    field :name, :string
    field :url, :string
    field :api_key, :string, redact: true
    field :position, :integer
    field :enabled, :boolean, default: true

    timestamps(type: :utc_datetime)
  end

  @doc "A new Sonarr or Radarr. `position` is set by `Thalia.Metadata`."
  def create_changeset(config, attrs) do
    config
    |> cast(attrs, [:kind, :name, :url, :api_key, :enabled])
    |> validate_inclusion(:kind, [:sonarr, :radarr], message: "must be Sonarr or Radarr")
    |> validate()
  end

  @doc "Name, URL, key and whether it's used. The kind stays what it was."
  def update_changeset(config, attrs) do
    config
    |> cast(attrs, [:name, :url, :api_key, :enabled])
    |> validate()
  end

  defp validate(changeset) do
    changeset = validate_required(changeset, [:kind, :name])

    if get_field(changeset, :kind) == :local do
      changeset
    else
      # Pasted values often bring a space or newline along, which would end up in the request.
      changeset
      |> update_change(:url, &String.trim/1)
      |> update_change(:api_key, &String.trim/1)
      |> validate_required([:url, :api_key])
      |> validate_format(:url, ~r/^https?:\/\/[^\s\/]+(\/\S*)?$/,
        message: "must be an http:// or https:// address, without spaces"
      )
    end
  end
end

defmodule Thalia.OAuth.AuthorizationCode do
  @moduledoc """
  A code from `/oauth/authorize`, exchanged once at `/oauth/token`. Only its
  hash is stored. See `Thalia.OAuth.exchange_code/1`.
  """
  use Ecto.Schema

  @type t :: %__MODULE__{}

  schema "oauth_authorization_codes" do
    field :code_hash, :binary, redact: true
    belongs_to :client, Thalia.Apps.Client, references: :client_id, type: :binary_id
    belongs_to :user, Thalia.Accounts.User
    field :redirect_uri, :string
    field :code_challenge, :string
    field :scopes, {:array, :string}, default: []
    field :nonce, :string
    field :auth_time, :utc_datetime
    field :expires_at, :utc_datetime
    field :used_at, :utc_datetime
    field :family_id, :string

    timestamps(type: :utc_datetime, updated_at: false)
  end
end

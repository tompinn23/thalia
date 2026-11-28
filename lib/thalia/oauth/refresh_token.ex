defmodule Thalia.OAuth.RefreshToken do
  @moduledoc """
  A refresh token (only its hash is stored). Each use replaces it with a new
  one in the same `family_id`; a family is one sign-in on one device. See
  `Thalia.OAuth.refresh/2`.
  """
  use Ecto.Schema

  @type t :: %__MODULE__{}

  schema "oauth_refresh_tokens" do
    field :token_hash, :binary, redact: true
    field :family_id, :string
    belongs_to :client, Thalia.Apps.Client, references: :client_id, type: :binary_id
    belongs_to :user, Thalia.Accounts.User
    field :scopes, {:array, :string}, default: []
    field :auth_time, :utc_datetime
    field :user_agent, :string
    field :last_used_at, :utc_datetime
    field :expires_at, :utc_datetime
    field :replaced_at, :utc_datetime
    field :revoked_at, :utc_datetime

    timestamps(type: :utc_datetime, updated_at: false)
  end
end

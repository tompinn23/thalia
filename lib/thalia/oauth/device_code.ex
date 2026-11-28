defmodule Thalia.OAuth.DeviceCode do
  @moduledoc """
  A device's request to be signed in (RFC 8628). The device polls with the
  device code (only its hash is stored); a person types `user_code` on
  `/connect` and approves or denies it. See `Thalia.OAuth.start_device/1`.
  """
  use Ecto.Schema

  @type t :: %__MODULE__{}

  schema "oauth_device_codes" do
    field :device_code_hash, :binary, redact: true
    field :user_code, :string
    belongs_to :client, Thalia.Apps.Client, references: :client_id, type: :binary_id
    field :scopes, {:array, :string}, default: []
    field :status, :string, default: "pending"
    belongs_to :user, Thalia.Accounts.User
    field :auth_time, :utc_datetime
    field :interval, :integer, default: 5
    field :last_polled_at, :utc_datetime
    field :expires_at, :utc_datetime
    field :used_at, :utc_datetime

    timestamps(type: :utc_datetime)
  end
end

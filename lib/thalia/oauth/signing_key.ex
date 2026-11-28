defmodule Thalia.OAuth.SigningKey do
  @moduledoc """
  An RSA key that signs access tokens and id_tokens. The private half never
  leaves the server; the public half is published at `/oauth/jwks`. See
  `Thalia.OAuth.Keys`.
  """
  use Ecto.Schema

  @type t :: %__MODULE__{}

  @primary_key {:kid, :string, autogenerate: false}
  schema "signing_keys" do
    field :use, :string, default: "access_token"
    field :alg, :string, default: "RS256"
    field :private_jwk, :string, redact: true
    field :activates_at, :utc_datetime
    field :retired_at, :utc_datetime

    timestamps(
      type: :utc_datetime,
      inserted_at: :created_at,
      inserted_at_source: :inserted_at,
      updated_at: false
    )
  end
end

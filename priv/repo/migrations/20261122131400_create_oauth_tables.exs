defmodule Thalia.Repo.Migrations.CreateOauthTables do
  use Ecto.Migration

  # Codes and tokens are stored as SHA-256 hashes (32 bytes), never as the
  # value handed out, like users_tokens. A database leak then can't be
  # replayed against the server.

  def change do
    create table(:oauth_clients, primary_key: false) do
      add :client_id, :uuid, primary_key: true
      add :name, :string, null: false
      # ecto_sqlite3 stores arrays as JSON text.
      add :redirect_uris, {:array, :string}, null: false, default: []
      add :scopes, {:array, :string}, null: false, default: []
      add :grant_types, {:array, :string}, null: false, default: []
      add :built_in, :boolean, null: false, default: false

      timestamps(type: :utc_datetime)
    end

    # One row per /oauth/authorize that succeeded; exchanged once at /oauth/token.
    create table(:oauth_authorization_codes) do
      add :code_hash, :binary, null: false
      add :client_id, client_ref(), null: false
      add :user_id, references(:users, on_delete: :delete_all), null: false
      add :redirect_uri, :string, null: false
      add :code_challenge, :string, null: false
      add :scopes, {:array, :string}, null: false, default: []
      add :nonce, :string
      add :auth_time, :utc_datetime, null: false
      add :expires_at, :utc_datetime, null: false
      add :used_at, :utc_datetime
      # The refresh-token family the exchange started. If the code is used
      # again (a replay), that family is revoked.
      add :family_id, :string

      timestamps(type: :utc_datetime, updated_at: false)
    end

    create unique_index(:oauth_authorization_codes, [:code_hash])
    create index(:oauth_authorization_codes, [:user_id])

    # RFC 8628: a TV asks for a code, a person approves it at /connect, the TV polls.
    create table(:oauth_device_codes) do
      # What the TV polls with.
      add :device_code_hash, :binary, null: false
      # What the person types, e.g. "BCDF-GHJK". Short-lived and rate limited,
      # so it's kept as-is to be shown back on /connect.
      add :user_code, :string, null: false
      add :client_id, client_ref(), null: false
      add :scopes, {:array, :string}, null: false, default: []
      # "pending", "approved", "denied"; "expired" follows from expires_at.
      add :status, :string, null: false, default: "pending"
      # Who approved or denied it; nil while pending.
      add :user_id, references(:users, on_delete: :delete_all)
      add :auth_time, :utc_datetime
      # Seconds between polls. Raised by 5 each time the TV polls too fast (slow_down).
      add :interval, :integer, null: false, default: 5
      add :last_polled_at, :utc_datetime
      add :expires_at, :utc_datetime, null: false
      # Set when tokens are handed out, so they're handed out only once.
      add :used_at, :utc_datetime

      timestamps(type: :utc_datetime)
    end

    create unique_index(:oauth_device_codes, [:device_code_hash])
    create unique_index(:oauth_device_codes, [:user_code])

    # Each refresh replaces the token with a new one in the same family. A
    # family is one sign-in on one device: it's what the Devices pages list
    # and what "sign out" revokes.
    create table(:oauth_refresh_tokens) do
      add :token_hash, :binary, null: false
      # Random, shared by every token in one chain of refreshes. Doubles as
      # the Device id in the API.
      add :family_id, :string, null: false
      add :client_id, client_ref(), null: false
      add :user_id, references(:users, on_delete: :delete_all), null: false
      add :scopes, {:array, :string}, null: false, default: []
      # Carried along so refreshed id_tokens keep the original sign-in time.
      add :auth_time, :utc_datetime, null: false
      add :user_agent, :string
      add :last_used_at, :utc_datetime
      add :expires_at, :utc_datetime, null: false
      # Set when this token is swapped for a new one. Seeing a replaced
      # token again means it was stolen: revoke the whole family.
      add :replaced_at, :utc_datetime
      add :revoked_at, :utc_datetime

      timestamps(type: :utc_datetime, updated_at: false)
    end

    create unique_index(:oauth_refresh_tokens, [:token_hash])
    create index(:oauth_refresh_tokens, [:family_id])
    create index(:oauth_refresh_tokens, [:user_id])

    # RS256 keys for access tokens and id_tokens (and later media URLs).
    # Public halves are served at /oauth/jwks. See Thalia.Security.Key.
    create table(:signing_keys, primary_key: false) do
      # Goes in each JWT's header so verifiers know which key to use.
      add :kid, :string, primary_key: true
      # "access_token" or "media_url".
      add :use, :string, null: false
      add :alg, :string, null: false, default: "RS256"
      # The private key as a JWK (JSON). Never leaves the server.
      add :private_jwk, :text, null: false
      # Published from inserted_at, signs from activates_at, verifies until retired_at.
      add :activates_at, :utc_datetime, null: false
      add :retired_at, :utc_datetime

      timestamps(type: :utc_datetime, updated_at: false)
    end

    create index(:signing_keys, [:use])

    # See Thalia.Security.AuditEvent for the types. Rows outlive their
    # users: user_id is cleared on delete and username keeps who it was.
    create table(:audit_events) do
      add :type, :string, null: false
      add :user_id, references(:users, on_delete: :nilify_all)
      add :username, :string
      add :actor_id, references(:users, on_delete: :nilify_all)
      add :client_id, :string
      add :ip, :string
      add :detail, :string

      timestamps(type: :utc_datetime, updated_at: false)
    end

    create index(:audit_events, [:inserted_at])
    create index(:audit_events, [:user_id])
  end

  defp client_ref do
    references(:oauth_clients, column: :client_id, type: :uuid, on_delete: :delete_all)
  end
end

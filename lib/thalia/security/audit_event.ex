defmodule Thalia.Security.AuditEvent do
  @moduledoc """
  Something security-related that happened (`Thalia.Security.record/2`). Renders as the API's
  `AuditEvent`. `type` is one of: setup, sign_in, sign_in_failed, signed_out_everywhere,
  user_created, user_deleted, role_changed, user_disabled, user_enabled, password_changed,
  device_approved, device_denied, device_revoked, refresh_token_reused, code_replayed,
  client_created, client_deleted, keys_rotated, setting_changed.
  `user_id` is whom it concerns, with their `username` as it was; `actor_id` who did it, when
  someone else did (an admin). `ip` is the client's address, where the request had one.
  """
  use Ecto.Schema

  @type t :: %__MODULE__{
          id: integer() | nil,
          at: DateTime.t() | nil,
          type: String.t(),
          user_id: integer() | nil,
          username: String.t() | nil,
          actor_id: integer() | nil,
          ip: String.t() | nil,
          detail: String.t() | nil
        }

  # The table's foreign keys null user_id and actor_id when the account goes; the username
  # stays. `at` is the inserted_at column.
  schema "audit_events" do
    field :type, :string
    field :user_id, :integer
    field :username, :string
    field :actor_id, :integer
    field :ip, :string
    field :detail, :string

    timestamps(
      type: :utc_datetime,
      inserted_at: :at,
      inserted_at_source: :inserted_at,
      updated_at: false
    )
  end
end

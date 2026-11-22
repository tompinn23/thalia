defmodule Thalia.Security.AuditEvent do
  @moduledoc """
  Something security-related that happened. Renders as the API's `AuditEvent`.

  `type` is one of: setup, sign_in, sign_in_failed, sign_in_throttled,
  signed_out_everywhere, user_created, user_deleted, role_changed,
  user_disabled, user_enabled, password_changed, access_changed,
  device_approved, device_denied, device_revoked, refresh_token_reused,
  code_replayed, identity_linked, identity_unlinked, client_created,
  client_deleted, keys_rotated.

  `user_id` is whom it concerns; `actor_id` who did it, when someone else did
  (an admin).
  """

  @type t :: %__MODULE__{
          id: integer(),
          at: DateTime.t() | nil,
          type: String.t(),
          user_id: integer() | nil,
          username: String.t() | nil,
          actor_id: integer() | nil,
          ip: String.t() | nil,
          detail: String.t() | nil
        }

  defstruct id: nil,
            at: nil,
            type: "",
            user_id: nil,
            username: nil,
            actor_id: nil,
            ip: nil,
            detail: nil
end

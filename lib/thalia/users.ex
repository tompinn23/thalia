defmodule Thalia.Users do
  @moduledoc """
  Managing accounts (admin), and the devices any account is signed in on.

  This sits beside `Thalia.Accounts`, the real, generated sign-in code, and
  works with the same `Thalia.Accounts.User` schema. A "device" is roughly a
  session token (or, for apps, an OAuth refresh token): see `Thalia.Users.Device`.

  **Validation follows thalia's sign-in rules, not calliope's spec**:
  usernames are 3-30 of `a-z 0-9 _` (lowercased) and passwords at least 10
  characters, as in `Thalia.Accounts.User.registration_changeset/3`. Clients
  that send something the spec allows but thalia doesn't get a validation
  error.

  The spec's `User.libraries` (which libraries an account may see; nil for
  all) isn't modelled yet: it needs a join table and a
  `set_libraries(scope, user_id, ids | nil)` here when you get to it.

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.
  """

  alias Thalia.Accounts.{Scope, User}
  alias Thalia.Stub
  alias Thalia.Users.Device

  @doc "Every account, by username."
  @spec list_users(Scope.t()) :: [User.t()]
  def list_users(%Scope{} = _scope), do: Stub.reply([])

  @doc """
  Creates an account: `attrs` has `"username"`, `"password"` and optionally
  `"role"` ("user" or "admin"). Validate with
  `User.registration_changeset/3`; set the role in code, never cast it.
  """
  @spec create_user(Scope.t(), map()) ::
          {:ok, User.t()} | {:error, :not_implemented | Ecto.Changeset.t()}
  def create_user(%Scope{} = _scope, _attrs), do: Stub.not_implemented()

  @doc """
  Changes `"role"`, `"disabled"` and/or `"password"` (only those given).
  Disabling an account or setting its password signs it out everywhere. Must
  refuse to demote, disable or delete the last working admin
  (`{:error, :last_admin}`).
  """
  @spec update_user(Scope.t(), integer(), map()) ::
          {:ok, User.t()}
          | {:error, :not_implemented | :not_found | :last_admin | Ecto.Changeset.t()}
  def update_user(%Scope{} = _scope, _user_id, _attrs), do: Stub.not_implemented()

  @spec delete_user(Scope.t(), integer()) ::
          :ok | {:error, :not_implemented | :not_found | :last_admin}
  def delete_user(%Scope{} = _scope, _user_id), do: Stub.not_implemented()

  @doc "Where an account is signed in. `user_id` nil means the caller's own."
  @spec list_devices(Scope.t(), integer() | nil) :: [Device.t()]
  def list_devices(%Scope{} = _scope, _user_id \\ nil), do: Stub.reply([])

  @spec sign_out_device(Scope.t(), String.t()) :: :ok | {:error, :not_implemented | :not_found}
  def sign_out_device(%Scope{} = _scope, _device_id), do: Stub.not_implemented()

  @doc "Signs an account out on every device. `user_id` nil means the caller's own."
  @spec sign_out_everywhere(Scope.t(), integer() | nil) ::
          :ok | {:error, :not_implemented | :not_found}
  def sign_out_everywhere(%Scope{} = _scope, _user_id \\ nil), do: Stub.not_implemented()
end

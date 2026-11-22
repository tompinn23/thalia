defmodule Thalia.Users do
  @moduledoc """
  Managing other people's accounts (admin), and the devices any account is
  signed in on.

  This sits beside `Thalia.Accounts`, which is the real, generated sign-in
  code. When you implement these, build on `Thalia.Accounts.User` and
  `Thalia.Accounts.UserToken`: a "device" is roughly a session token (or, for
  apps, an OAuth refresh token).

  > #### Stubs {: .warning}
  >
  > Reads return empty data; changes return `{:error, :not_implemented}`.

  An account is `%{id: 1, username: "ana", role: "admin" | "user", disabled:
  false, inserted_at: ~U[...]}`. A device is `%{id: "…", client: "Web",
  device: "Firefox on Windows", signed_in_at: ~U[...], last_used_at: ~U[...]}`.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @spec list_users(Scope.t()) :: [map()]
  def list_users(%Scope{} = _scope), do: Stub.reply([])

  @doc "`attrs` has `\"username\"`, `\"password\"` and `\"role\"`."
  @spec create_user(Scope.t(), map()) :: {:ok, map()} | {:error, term()}
  def create_user(%Scope{} = _scope, _attrs), do: Stub.not_implemented()

  @doc """
  Changes `"role"`, `"disabled"` or `"password"`. Should refuse to demote or
  disable the last admin.
  """
  @spec update_user(Scope.t(), integer(), map()) :: {:ok, map()} | {:error, term()}
  def update_user(%Scope{} = _scope, _user_id, _attrs), do: Stub.not_implemented()

  @spec delete_user(Scope.t(), integer()) :: :ok | {:error, term()}
  def delete_user(%Scope{} = _scope, _user_id), do: Stub.not_implemented()

  @doc "Where an account is signed in. `user_id` nil means the caller's own."
  @spec list_devices(Scope.t(), integer() | nil) :: [map()]
  def list_devices(%Scope{} = _scope, _user_id \\ nil), do: Stub.reply([])

  @spec sign_out_device(Scope.t(), String.t()) :: :ok | {:error, term()}
  def sign_out_device(%Scope{} = _scope, _device_id), do: Stub.not_implemented()

  @doc "Signs an account out on every device. `user_id` nil means the caller's own."
  @spec sign_out_everywhere(Scope.t(), integer() | nil) :: :ok | {:error, term()}
  def sign_out_everywhere(%Scope{} = _scope, _user_id \\ nil), do: Stub.not_implemented()
end

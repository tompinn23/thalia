defmodule Thalia.Users do
  @moduledoc """
  Managing accounts (admin), and the devices any account is signed in on.

  This sits beside `Thalia.Accounts`, the real, generated sign-in code, and
  works with the same `Thalia.Accounts.User` schema. A "device" is one app's
  sign-in: a family of OAuth refresh tokens (see `Thalia.Users.Device`). Browser
  sessions aren't listed, but signing out everywhere ends them too.

  **Validation follows thalia's sign-in rules, not calliope's spec**:
  usernames are 3-30 of `a-z 0-9 _` (lowercased) and passwords at least 10
  characters, as in `Thalia.Accounts.User.registration_changeset/3`. Clients
  that send something the spec allows but thalia doesn't get a validation
  error.

  The spec's `User.libraries` (which libraries an account may see; nil for
  all) isn't modelled yet: it needs a join table and a
  `set_libraries(scope, user_id, ids | nil)` here when you get to it.
  """

  import Ecto.Query
  import Ecto.Changeset, only: [put_change: 3, validate_inclusion: 3, add_error: 3]

  alias Thalia.Accounts.{Scope, User, UserToken}
  alias Thalia.OAuth
  alias Thalia.OAuth.RefreshToken
  alias Thalia.Repo
  alias Thalia.Security
  alias Thalia.Users.Device

  @roles ~w(user admin)

  @doc "Every account, by username."
  @spec list_users(Scope.t()) :: [User.t()]
  def list_users(%Scope{} = _scope), do: Repo.all(from(u in User, order_by: u.username))

  @doc "One account, or nil."
  @spec get_user(Scope.t(), integer()) :: User.t() | nil
  def get_user(%Scope{} = _scope, user_id), do: Repo.get(User, user_id)

  @doc """
  Creates an account: `attrs` has `"username"`, `"password"` and optionally
  `"role"` ("user" or "admin").
  """
  @spec create_user(Scope.t(), map()) :: {:ok, User.t()} | {:error, Ecto.Changeset.t()}
  def create_user(%Scope{} = scope, attrs) do
    with {:ok, user} <-
           %User{} |> User.registration_changeset(attrs) |> put_role(attrs) |> Repo.insert() do
      Security.record("user_created", user: user, by: scope, detail: user.role)
      {:ok, user}
    end
  end

  @doc """
  Changes `"role"`, `"disabled"` and/or `"password"` (only those given).
  Disabling an account or setting its password signs it out everywhere. Refuses
  to demote or disable the last working admin (`{:error, :last_admin}`).
  """
  @spec update_user(Scope.t(), integer(), map()) ::
          {:ok, User.t()} | {:error, :not_found | :last_admin | Ecto.Changeset.t()}
  def update_user(%Scope{} = scope, user_id, attrs) do
    with {:ok, user} <- fetch_user(user_id) do
      changeset =
        user
        |> password(attrs)
        |> put_role(attrs)
        |> put_disabled(attrs)

      still_admin? =
        Ecto.Changeset.get_field(changeset, :role) == "admin" and
          not Ecto.Changeset.get_field(changeset, :disabled)

      with :ok <- keep_an_admin(user, still_admin?) do
        Repo.transact(fn ->
          with {:ok, updated} <- Repo.update(changeset) do
            # password_changeset hashes the password and drops :password from the changes.
            signs_out? =
              changeset.changes[:disabled] == true or
                Map.has_key?(changeset.changes, :hashed_password)

            if signs_out?, do: sign_out_user(updated.id)
            record_changes(scope, user, updated, changeset.changes)
            {:ok, updated}
          end
        end)
      end
    end
  end

  @doc """
  Changes the caller's own password. Needs the current one when the account has one, so a
  token alone can't take the account over; signs the account out everywhere, like an admin
  setting it. There's no throttling of wrong current passwords yet.
  """
  @spec change_own_password(Scope.t(), String.t() | nil, String.t()) ::
          :ok | {:error, :wrong_password | Ecto.Changeset.t()}
  def change_own_password(%Scope{user: user} = scope, current, new) do
    if is_nil(user.hashed_password) or User.valid_password?(user, current || "") do
      with {:ok, _user} <- update_user(scope, user.id, %{"password" => new}), do: :ok
    else
      {:error, :wrong_password}
    end
  end

  @spec delete_user(Scope.t(), integer()) :: :ok | {:error, :not_found | :last_admin}
  def delete_user(%Scope{} = scope, user_id) do
    with {:ok, user} <- fetch_user(user_id),
         :ok <- keep_an_admin(user, false) do
      # While the account exists: the event's user_id refers to it, and is nulled with it.
      Security.record("user_deleted", user: user, by: scope)
      Repo.delete!(user)
      :ok
    end
  end

  @doc "Where an account is signed in, latest first. `user_id` nil means the caller's own."
  @spec list_devices(Scope.t(), integer() | nil) :: [Device.t()]
  def list_devices(%Scope{} = scope, user_id \\ nil) do
    now = DateTime.utc_now(:second)

    from(t in RefreshToken,
      join: c in assoc(t, :client),
      where:
        t.user_id == ^(user_id || scope.user.id) and is_nil(t.revoked_at) and
          is_nil(t.replaced_at) and t.expires_at > ^now,
      order_by: [desc: coalesce(t.last_used_at, t.inserted_at)],
      select: %Device{
        id: t.family_id,
        client_id: t.client_id,
        client_name: c.name,
        device: t.user_agent,
        signed_in_at: t.auth_time,
        last_used_at: coalesce(t.last_used_at, t.inserted_at)
      }
    )
    |> Repo.all()
  end

  @doc "Signs out one device: the caller's own, or anyone's for an admin."
  @spec sign_out_device(Scope.t(), String.t()) :: :ok | {:error, :not_found}
  def sign_out_device(%Scope{} = scope, device_id) do
    owners = from(t in RefreshToken, where: t.family_id == ^device_id, select: t.user_id)

    case Repo.all(owners) |> Enum.uniq() do
      [owner_id] when owner_id == scope.user.id ->
        revoke_device(scope, owner_id, device_id)

      [owner_id] ->
        if Scope.admin?(scope), do: revoke_device(scope, owner_id, device_id), else: not_found()

      [] ->
        not_found()
    end
  end

  defp revoke_device(scope, owner_id, device_id) do
    :ok = OAuth.revoke_family(device_id)

    Security.record("device_revoked",
      user: Repo.get(User, owner_id),
      by: scope,
      detail: device_id
    )
  end

  @doc "Signs an account out on every device and browser. `user_id` nil means the caller's own."
  @spec sign_out_everywhere(Scope.t(), integer() | nil) :: :ok | {:error, :not_found}
  def sign_out_everywhere(%Scope{} = scope, user_id \\ nil) do
    with {:ok, user} <- fetch_user(user_id || scope.user.id) do
      Security.record("signed_out_everywhere", user: user, by: scope)
      sign_out_user(user.id)
    end
  end

  @spec sign_out_user(integer()) :: :ok
  defp sign_out_user(user_id) do
    Repo.delete_all(from(t in UserToken, where: t.user_id == ^user_id))

    Repo.update_all(
      from(t in RefreshToken, where: t.user_id == ^user_id and is_nil(t.revoked_at)),
      set: [revoked_at: DateTime.utc_now(:second)]
    )

    :ok
  end

  # One event per thing an update changed: role, switched off or on, password.
  defp record_changes(scope, before, updated, changes) do
    if Map.has_key?(changes, :role),
      do:
        Security.record("role_changed",
          user: updated,
          by: scope,
          detail: "#{before.role} → #{updated.role}"
        )

    case changes[:disabled] do
      true -> Security.record("user_disabled", user: updated, by: scope)
      false -> Security.record("user_enabled", user: updated, by: scope)
      nil -> :ok
    end

    if Map.has_key?(changes, :hashed_password),
      do: Security.record("password_changed", user: updated, by: scope)

    :ok
  end

  @spec not_found() :: {:error, :not_found}
  defp not_found, do: {:error, :not_found}

  @spec fetch_user(integer()) :: {:ok, User.t()} | {:error, :not_found}
  defp fetch_user(user_id) do
    case Repo.get(User, user_id) do
      nil -> {:error, :not_found}
      user -> {:ok, user}
    end
  end

  # The role is set in code from `"role"`, never cast with the rest.
  @spec put_role(Ecto.Changeset.t(), map()) :: Ecto.Changeset.t()
  defp put_role(changeset, %{"role" => role}),
    do: changeset |> put_change(:role, role) |> validate_inclusion(:role, @roles)

  defp put_role(changeset, _attrs), do: changeset

  @spec put_disabled(Ecto.Changeset.t(), map()) :: Ecto.Changeset.t()
  defp put_disabled(changeset, %{"disabled" => disabled}) when is_boolean(disabled),
    do: put_change(changeset, :disabled, disabled)

  defp put_disabled(changeset, %{"disabled" => disabled}) when disabled in ["true", "false"],
    do: put_change(changeset, :disabled, disabled == "true")

  defp put_disabled(changeset, %{"disabled" => _other}),
    do: add_error(changeset, :disabled, "must be true or false")

  defp put_disabled(changeset, _attrs), do: changeset

  @spec password(User.t(), map()) :: Ecto.Changeset.t()
  defp password(user, %{"password" => _} = attrs),
    do: User.password_changeset(user, Map.take(attrs, ["password"]))

  defp password(user, _attrs), do: Ecto.Changeset.change(user)

  # Fails when `user` is the only working admin and wouldn't be one after the change.
  @spec keep_an_admin(User.t(), boolean()) :: :ok | {:error, :last_admin}
  defp keep_an_admin(%User{role: "admin", disabled: false} = user, false) do
    others =
      from(u in User, where: u.role == "admin" and not u.disabled and u.id != ^user.id)
      |> Repo.aggregate(:count)

    if others == 0, do: {:error, :last_admin}, else: :ok
  end

  defp keep_an_admin(_user, _still_admin?), do: :ok
end

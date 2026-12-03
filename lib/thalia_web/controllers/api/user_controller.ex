defmodule ThaliaWeb.API.UserController do
  @moduledoc """
  Accounts, for admins (`Thalia.Users`):

    * `GET` and `POST /api/v1/users` (`listUsers`, `createUser`)
    * `PATCH` and `DELETE /api/v1/users/:userId` (`changeUser`, `deleteUser`): role, disabled,
      password; the last working admin can't be demoted, disabled or deleted (409)
    * `POST /api/v1/users/:userId/sign-out` (`signOutUser`)
    * `GET /api/v1/users/:userId/devices` (`listUserDevices`) and
      `DELETE /api/v1/users/:userId/devices/:deviceId` (`revokeUserDevice`)

  Not here: `PUT /api/v1/users/:userId/libraries`, since per-account libraries aren't modelled.
  Usernames and passwords follow thalia's sign-in rules (see `Thalia.Users`).
  """
  use ThaliaWeb, :controller

  import ThaliaWeb.API.Auth, only: [require_admin: 2]

  alias Thalia.Users
  alias ThaliaWeb.API.Params

  action_fallback ThaliaWeb.API.FallbackController

  plug :require_admin

  def index(conn, _params), do: render(conn, :index, users: Users.list_users(scope(conn)))

  def create(conn, params) do
    attrs = Map.take(params, ["username", "password", "role"])

    case Users.create_user(scope(conn), attrs) do
      {:ok, user} -> conn |> put_status(:created) |> render(:show, user: user)
      {:error, changeset} -> taken_or(changeset)
    end
  end

  def update(conn, %{"userId" => user_id} = params) do
    with {:ok, id} <- Params.id(user_id),
         {:ok, user} <-
           Users.update_user(scope(conn), id, Map.take(params, ["role", "disabled", "password"])) do
      render(conn, :show, user: user)
    end
  end

  def delete(conn, %{"userId" => user_id}) do
    with {:ok, id} <- Params.id(user_id),
         :ok <- Users.delete_user(scope(conn), id) do
      send_resp(conn, :no_content, "")
    end
  end

  def sign_out(conn, %{"userId" => user_id}) do
    with {:ok, id} <- Params.id(user_id),
         :ok <- Users.sign_out_everywhere(scope(conn), id) do
      send_resp(conn, :no_content, "")
    end
  end

  def devices(conn, %{"userId" => user_id}) do
    with {:ok, id} <- Params.id(user_id),
         %{} <- Users.get_user(scope(conn), id) do
      render(conn, :devices, devices: Users.list_devices(scope(conn), id))
    end
  end

  # Only one of this account's own devices: an id from another account is 404 here.
  def revoke_device(conn, %{"userId" => user_id, "deviceId" => device_id}) do
    with {:ok, id} <- Params.id(user_id),
         true <-
           Enum.any?(Users.list_devices(scope(conn), id), &(&1.id == device_id)) ||
             {:error, :not_found},
         :ok <- Users.sign_out_device(scope(conn), device_id) do
      send_resp(conn, :no_content, "")
    end
  end

  # A taken username is 409, as the spec has it; other invalid input stays 400.
  defp taken_or(changeset) do
    taken? =
      Enum.any?(changeset.errors, fn {field, {_message, opts}} ->
        field == :username and
          (opts[:validation] == :unsafe_unique or opts[:constraint] == :unique)
      end)

    if taken?, do: {:error, {:conflict, "That username is taken"}}, else: {:error, changeset}
  end

  defp scope(conn), do: conn.assigns.current_scope
end

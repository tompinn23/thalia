defmodule ThaliaWeb.API.UserJSON do
  @moduledoc """
  Accounts as the API's `User`, and where they're signed in as its `Device`. Every account may
  see every library (per-account libraries aren't modelled), so `libraries` is null.
  """

  import ThaliaWeb.API.JSONHelpers

  alias Thalia.Accounts.User
  alias Thalia.Users.Device

  def index(%{users: users}), do: Enum.map(users, &user/1)

  def show(%{user: user}), do: user(user)

  def devices(%{devices: devices}), do: Enum.map(devices, &device/1)

  def user(%User{} = user) do
    %{
      id: user.id,
      username: user.username,
      role: user.role,
      createdAt: datetime(user.inserted_at),
      disabled: user.disabled,
      libraries: nil
    }
  end

  defp device(%Device{} = device) do
    %{
      id: device.id,
      clientId: device.client_id,
      device: device.device,
      signedIn: datetime(device.signed_in_at),
      lastUsed: datetime(device.last_used_at)
    }
  end
end

defmodule Thalia.Users.Device do
  @moduledoc """
  Somewhere an account is signed in: a browser session or an app's refresh
  token. Renders as the API's `Device` schema under `/me/devices` and
  `/users/{id}/devices` (not to be confused with `Thalia.Media.Device`, what a
  device can play).

  `device` is the User-Agent it last refreshed with.
  """

  @type t :: %__MODULE__{
          id: String.t(),
          client_id: String.t(),
          device: String.t() | nil,
          signed_in_at: DateTime.t() | nil,
          last_used_at: DateTime.t() | nil
        }

  defstruct id: nil, client_id: "", device: nil, signed_in_at: nil, last_used_at: nil
end

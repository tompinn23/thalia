defmodule Thalia.DeviceAuth do
  @moduledoc """
  Signing in a TV or other device with a code (the OAuth device flow,
  RFC 8628). The device shows a code; the user types it on `/connect`,
  sees which app is asking for what, and allows or denies it.

  The protocol side (making codes, polling) is in `Thalia.OAuth`; this is
  the person's side.

  Not done yet: counting wrong codes per account (RFC 8628 §5.1). Codes are
  8 of 20 letters and last 10 minutes, and guessing needs a signed-in
  account, so it's a nice-to-have rather than urgent.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.OAuth
  alias Thalia.Security

  @doc """
  What a code is asking for: `{:ok, %{user_code: "BCDF-GHJK", client: "calliope
  for tvOS", grants: ["Browse your libraries", "Play"]}}`. Only lists what
  the user's role would actually grant.
  """
  @spec lookup(Scope.t(), String.t()) ::
          {:ok, %{user_code: String.t(), client: String.t(), grants: [String.t()]}}
          | {:error, :not_found}
  def lookup(%Scope{user: user}, user_code) do
    case OAuth.get_pending_device(user_code) do
      nil ->
        {:error, :not_found}

      device ->
        {:ok,
         %{
           user_code: device.user_code,
           client: device.client.name,
           grants: OAuth.describe_scopes(device.scopes, user)
         }}
    end
  end

  @spec decide(Scope.t(), String.t(), boolean()) :: :ok | {:error, :not_found | :disabled}
  def decide(%Scope{user: user} = scope, user_code, approve?) do
    with :ok <- OAuth.decide_device(user, user_code, approve?) do
      type = if approve?, do: "device_approved", else: "device_denied"
      Security.record(type, user: user, by: scope, detail: "code #{user_code}")
    end
  end
end

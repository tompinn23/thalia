defmodule Thalia.DeviceAuth do
  @moduledoc """
  Signing in a TV or other device with a code (the OAuth device flow,
  RFC 8628). The device shows a code; the user types it on `/connect`,
  sees which app is asking for what, and allows or denies it.

  > #### Stubs {: .warning}
  >
  > `lookup/2` finds nothing; `decide/3` returns `{:error, :not_implemented}`.
  """

  alias Thalia.Accounts.Scope
  alias Thalia.Stub

  @doc """
  What a code is asking for: `{:ok, %{user_code: "BCDF-GHJK", client: "calliope
  for tvOS", grants: ["Browse your libraries", "Play"]}}`.
  """
  @spec lookup(Scope.t(), String.t()) :: {:ok, map()} | {:error, term()}
  def lookup(%Scope{} = _scope, _user_code), do: Stub.reply({:error, :not_found})

  @spec decide(Scope.t(), String.t(), boolean()) :: :ok | {:error, term()}
  def decide(%Scope{} = _scope, _user_code, _approve?), do: Stub.not_implemented()
end

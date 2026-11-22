defmodule Thalia.Setup do
  @moduledoc """
  First run: creating the first admin on a server that has no accounts yet.

  calliope printed a one-time setup token to its log when it started with no
  accounts; whoever has the token can create the admin. That stops a stranger
  on the network from claiming a fresh server.

  > #### Stubs {: .warning}
  >
  > `open?/0` returns false, so `/setup` says the server is set up already.
  > Until you implement this, make an admin with `mix run priv/repo/seeds.exs`.
  """

  alias Thalia.Stub

  @doc "Whether the server still needs its first admin."
  @spec open?() :: boolean()
  def open?, do: Stub.reply(false)

  @doc """
  Creates the first admin if `token` is the setup token. `attrs` has
  `"token"`, `"username"` and `"password"`.
  """
  @spec create_admin(map()) :: {:ok, Thalia.Accounts.User.t()} | {:error, term()}
  def create_admin(_attrs), do: Stub.not_implemented()
end

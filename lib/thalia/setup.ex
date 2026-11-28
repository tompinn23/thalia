defmodule Thalia.Setup do
  @moduledoc """
  First run: creating the first admin on a server that has no accounts yet.

  calliope prints a one-time setup token to its log when it starts with no
  accounts; whoever has the token can create the admin. That stops a stranger
  on the network from claiming a fresh server.

  **Validation follows thalia's sign-in rules, not calliope's spec**: the
  admin's username and password must pass
  `Thalia.Accounts.User.registration_changeset/3` (3-30 of `a-z 0-9 _`,
  passwords of 10 or more).

  > #### Stubs {: .warning}
  >
  > `open?/0` returns false, so `/setup` says the server is set up already.
  > Until you implement this, make an admin with `mix run priv/repo/seeds.exs`.
  """

  alias Thalia.Stub

  @doc "Whether the server still needs its first admin (no accounts yet)."
  @spec open?() :: boolean()
  def open?, do: Stub.reply(false)

  @doc """
  Creates the first admin if `"token"` is the setup token. `attrs` also has
  `"username"` and `"password"`. Errors: `:wrong_token`, `:already_set_up`,
  `:too_many_attempts`, or a changeset.
  """
  @spec create_admin(map()) ::
          {:ok, Thalia.Accounts.User.t()}
          | {:error,
             :not_implemented
             | :wrong_token
             | :already_set_up
             | :too_many_attempts
             | Ecto.Changeset.t()}
  def create_admin(_attrs), do: Stub.not_implemented()
end

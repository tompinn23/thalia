# Script for populating the database. You can run it as:
#
#     mix run priv/repo/seeds.exs
#
# It is also run by `mix ecto.setup` and `mix ecto.reset`.
#
# Creates an admin account, so the /admin pages can be used before first-run
# setup (Thalia.Setup) is implemented. Choose the name and password with
# environment variables, or take the defaults:
#
#     THALIA_ADMIN=admin THALIA_ADMIN_PASSWORD="a long password" mix run priv/repo/seeds.exs

alias Thalia.Accounts
alias Thalia.Repo

username = System.get_env("THALIA_ADMIN", "admin")
password = System.get_env("THALIA_ADMIN_PASSWORD", "password01")

case Accounts.get_user_by_username(username) do
  nil ->
    {:ok, user} = Accounts.register_user(%{username: username, password: password})
    # role is never cast from user input, so it is set directly here.
    Repo.update!(Ecto.Changeset.change(user, role: "admin"))
    IO.puts("Created admin #{inspect(username)} with password #{inspect(password)}")

  user ->
    Repo.update!(Ecto.Changeset.change(user, role: "admin"))
    IO.puts("#{inspect(username)} already exists; made sure it is an admin")
end

# calliope's iOS and TV apps, with fixed client ids (see Thalia.Apps).
Thalia.Apps.ensure_built_in_clients()
IO.puts("Made sure the built-in OAuth clients exist")

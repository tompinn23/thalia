defmodule Thalia.Release do
  @moduledoc """
  Tasks for a release, where there's no `mix`: run with `bin/thalia eval`, as
  `thalia.sh create-admin` does (scripts/package/thalia.sh). Each starts only the database.
  """

  alias Thalia.Accounts
  alias Thalia.Repo

  @doc """
  Makes `username` an admin: creates the account with `password` when there's none (the
  password must pass `Thalia.Accounts.User.registration_changeset/3`), else promotes it and
  leaves its password alone. Prints what it did; raises with the reasons when it can't.
  """
  @spec create_admin(String.t(), String.t()) :: :ok
  def create_admin(username, password) do
    {:ok, _result, _apps} =
      Ecto.Migrator.with_repo(Repo, fn _repo -> make_admin(username, password) end)

    :ok
  end

  @doc "As `create_admin/2`, with the database already running (seeds, tests)."
  @spec make_admin(String.t(), String.t()) :: Accounts.User.t()
  def make_admin(username, password) do
    case Accounts.get_user_by_username(username) do
      nil ->
        case Accounts.register_user(%{username: username, password: password}) do
          {:ok, user} ->
            # role is never cast from user input, so it's set directly here.
            admin = Repo.update!(Ecto.Changeset.change(user, role: "admin"))
            IO.puts("Created admin #{inspect(username)}")
            admin

          {:error, changeset} ->
            raise ArgumentError,
                  "can't create #{inspect(username)}: #{inspect(errors(changeset))}"
        end

      user ->
        admin = Repo.update!(Ecto.Changeset.change(user, role: "admin"))
        IO.puts("#{inspect(username)} already exists; it's an admin now (password unchanged)")
        admin
    end
  end

  # "should be at least 10 character(s)", with the changeset's values filled in.
  defp errors(changeset) do
    Ecto.Changeset.traverse_errors(changeset, fn {message, opts} ->
      Regex.replace(~r"%{(\w+)}", message, fn _, key ->
        opts |> Keyword.get(String.to_existing_atom(key), key) |> to_string()
      end)
    end)
  end
end

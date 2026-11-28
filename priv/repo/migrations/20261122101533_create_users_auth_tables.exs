defmodule Thalia.Repo.Migrations.CreateUsersAuthTables do
  use Ecto.Migration

  def change do
    create table(:users) do
      add :username, :string, null: false, collate: :nocase
      # Optional address used only for notifications, never for login.
      add :email, :string, collate: :nocase
      add :hashed_password, :string
      # "user" or "admin". Admins see the /admin pages.
      add :role, :string, null: false, default: "user"
      # Switched off by an admin: can't sign in.
      add :disabled, :boolean, null: false, default: false
      add :confirmed_at, :utc_datetime

      timestamps(type: :utc_datetime)
    end

    create unique_index(:users, [:username])
    # SQLite treats NULLs as distinct, so many users may have no email.
    create unique_index(:users, [:email])

    create table(:users_tokens) do
      add :user_id, references(:users, on_delete: :delete_all), null: false
      add :token, :binary, null: false, size: 32
      add :context, :string, null: false
      add :sent_to, :string
      add :authenticated_at, :utc_datetime

      timestamps(type: :utc_datetime, updated_at: false)
    end

    create index(:users_tokens, [:user_id])
    create unique_index(:users_tokens, [:context, :token])
  end
end

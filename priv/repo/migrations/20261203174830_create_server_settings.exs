defmodule Thalia.Repo.Migrations.CreateServerSettings do
  use Ecto.Migration

  # Admins' changes to server settings (Thalia.Server.Settings), as text: a key with no row
  # is at its default.
  def change do
    create table(:server_settings, primary_key: false) do
      add :key, :string, primary_key: true
      add :value, :string, null: false

      timestamps(type: :utc_datetime, inserted_at: false)
    end
  end
end

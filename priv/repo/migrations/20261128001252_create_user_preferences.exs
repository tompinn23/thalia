defmodule Thalia.Repo.Migrations.CreateUserPreferences do
  use Ecto.Migration

  def change do
    create table(:user_preferences, primary_key: false) do
      add :user_id, references(:users, on_delete: :delete_all), null: false, primary_key: true
      add :audio_languages, {:array, :string}, null: false, default: []
      add :subtitle_languages, {:array, :string}, null: false, default: []
      add :subtitle_mode, :string, null: false, default: "off"
    end
  end
end

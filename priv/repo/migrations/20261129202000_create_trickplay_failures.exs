defmodule Thalia.Repo.Migrations.CreateTrickplayFailures do
  use Ecto.Migration

  def change do
    create table(:trickplay_failures, primary_key: false) do
      add :file_id, references(:media_files, on_delete: :delete_all), primary_key: true
      add :size_bytes, :integer, null: false
      add :mtime, :utc_datetime, null: false
      add :message, :text, null: false
      add :failed_at, :utc_datetime, null: false
    end
  end
end

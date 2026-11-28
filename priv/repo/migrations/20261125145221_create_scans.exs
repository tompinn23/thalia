defmodule Thalia.Repo.Migrations.CreateScans do
  use Ecto.Migration

  def change do
    create table(:scans) do
      add :library_id, references(:libraries, on_delete: :delete_all), null: false
      add :status, :string, null: false
      add :queued_at, :utc_datetime_usec, null: false
      add :started_at, :utc_datetime_usec
      add :finished_at, :utc_datetime_usec
      add :files_found, :integer, null: false, default: 0
      add :files_added, :integer, null: false, default: 0
      add :files_updated, :integer, null: false, default: 0
      add :files_unchanged, :integer, null: false, default: 0
      add :files_removed, :integer, null: false, default: 0
      add :files_failed, :integer, null: false, default: 0
      add :keyframes_total, :integer, null: false, default: 0
      add :keyframes_done, :integer, null: false, default: 0
      add :error, :string
    end

    # Newest scans of a library first.
    create index(:scans, [:library_id, :queued_at])
  end
end

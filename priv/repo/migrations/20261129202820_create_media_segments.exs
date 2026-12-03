defmodule Thalia.Repo.Migrations.CreateMediaSegments do
  use Ecto.Migration

  def change do
    create table(:media_segments) do
      add :file_id, references(:media_files, on_delete: :delete_all), null: false
      add :type, :string, null: false
      add :start_ms, :integer, null: false
      add :end_ms, :integer, null: false
      add :source, :string, null: false
      add :confidence, :float, null: false
      add :created_at, :utc_datetime, null: false
    end

    create unique_index(:media_segments, [:file_id, :type])

    create table(:segment_analysis, primary_key: false) do
      add :file_id, references(:media_files, on_delete: :delete_all), primary_key: true
      add :size_bytes, :integer, null: false
      add :mtime, :utc_datetime, null: false
      add :version, :integer, null: false
      add :analyzed_at, :utc_datetime, null: false
    end
  end
end

defmodule Thalia.Repo.Migrations.CreateMediaFiles do
  use Ecto.Migration

  def change do
    create table(:media_files) do
      add :library_id, references(:libraries, on_delete: :delete_all), null: false
      add :path, :string, null: false
      add :size_bytes, :integer, null: false
      add :mtime, :utc_datetime, null: false
      add :container, :string
      add :duration_ms, :integer
      add :bit_rate, :integer
      add :probe_error, :string
      add :probe_version, :integer
      add :probed_at, :utc_datetime
      add :streams, {:array, :map}, null: false, default: []

      timestamps(type: :utc_datetime, inserted_at: :added_at)
    end

    create index(:media_files, [:library_id])
    create unique_index(:media_files, [:path])
  end
end

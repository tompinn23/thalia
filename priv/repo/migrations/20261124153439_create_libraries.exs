defmodule Thalia.Repo.Migrations.CreateLibraries do
  use Ecto.Migration

  def change do
    create table(:libraries) do
      add :name, :string, null: false
      add :type, :string, null: false
      add :naming, :map
      add :scan_interval_minutes, :integer
      add :auto_trickplay, :boolean, null: false, default: false

      timestamps(type: :utc_datetime)
    end

    create table(:library_roots) do
      add :library_id, references(:libraries, on_delete: :delete_all), null: false
      add :path, :string, null: false

      timestamps(type: :utc_datetime, updated_at: false)
    end

    create index(:library_roots, [:library_id])
    create unique_index(:library_roots, [:path])
  end
end

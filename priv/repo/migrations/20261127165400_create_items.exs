defmodule Thalia.Repo.Migrations.CreateItems do
  use Ecto.Migration

  def change do
    create table(:items) do
      add :library_id, references(:libraries, on_delete: :delete_all), null: false
      add :parent_id, references(:items, on_delete: :delete_all)
      add :key, :string, null: false
      add :type, :string, null: false
      add :title, :string, null: false
      add :sort_title, :string, null: false
      add :year, :integer
      add :season_number, :integer
      add :episode_number, :integer
      add :imdb_id, :string
      add :tmdb_id, :string
      add :tvdb_id, :string
      add :content_updated_at, :utc_datetime

      timestamps(type: :utc_datetime, inserted_at: :added_at)
    end

    create unique_index(:items, [:library_id, :key])
    create index(:items, [:parent_id])

    create table(:item_files, primary_key: false) do
      add :item_id, references(:items, on_delete: :delete_all), null: false, primary_key: true

      add :file_id, references(:media_files, on_delete: :delete_all),
        null: false,
        primary_key: true
    end

    create index(:item_files, [:file_id])
  end
end

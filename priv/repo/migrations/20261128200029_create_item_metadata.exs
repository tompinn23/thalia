defmodule Thalia.Repo.Migrations.CreateItemMetadata do
  use Ecto.Migration

  def change do
    create table(:item_metadata, primary_key: false) do
      add :item_id, references(:items, on_delete: :delete_all), primary_key: true
      add :title, :string
      add :overview, :text
      add :genres, {:array, :string}, null: false, default: []
      add :rating, :float
      add :air_date, :date
      add :network, :string
      add :imdb_id, :string
      add :tmdb_id, :string
      add :tvdb_id, :string
      add :collection_id, :string
      add :collection_name, :string
      add :images, :map, null: false, default: %{}
      add :sources, {:array, :string}, null: false, default: []
      add :asked, {:array, :string}, null: false, default: []
      add :fetched_at, :utc_datetime, null: false
    end
  end
end

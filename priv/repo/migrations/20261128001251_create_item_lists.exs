defmodule Thalia.Repo.Migrations.CreateItemLists do
  use Ecto.Migration

  def change do
    create table(:item_lists) do
      add :kind, :string, null: false
      add :owner_id, references(:users, on_delete: :delete_all)
      add :name, :string, null: false
      add :overview, :string
      add :source, :string, null: false, default: "manual"
      add :external_id, :string

      timestamps(type: :utc_datetime, inserted_at: :created_at)
    end

    create index(:item_lists, [:kind, :owner_id])
    create unique_index(:item_lists, [:external_id])

    create table(:item_list_items, primary_key: false) do
      add :list_id, references(:item_lists, on_delete: :delete_all),
        null: false,
        primary_key: true

      add :item_id, references(:items, on_delete: :delete_all), null: false, primary_key: true
      add :position, :integer, null: false
      add :added_at, :utc_datetime, null: false
    end

    create index(:item_list_items, [:item_id])
    create index(:item_list_items, [:list_id, :position])
  end
end

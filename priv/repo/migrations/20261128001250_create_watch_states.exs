defmodule Thalia.Repo.Migrations.CreateWatchStates do
  use Ecto.Migration

  def change do
    create table(:watch_states, primary_key: false) do
      add :user_id, references(:users, on_delete: :delete_all), null: false, primary_key: true
      add :item_id, references(:items, on_delete: :delete_all), null: false, primary_key: true
      add :position_ms, :integer, null: false, default: 0
      add :played, :boolean, null: false, default: false
      add :play_count, :integer, null: false, default: 0
      add :last_played_at, :utc_datetime
      add :updated_at, :utc_datetime, null: false
    end

    create index(:watch_states, [:user_id, :last_played_at])
    create index(:watch_states, [:item_id])
  end
end

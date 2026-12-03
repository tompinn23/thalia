defmodule Thalia.Repo.Migrations.AddChaptersToMediaFiles do
  use Ecto.Migration

  def change do
    alter table(:media_files) do
      add :chapters, {:array, :map}, null: false, default: []
    end
  end
end

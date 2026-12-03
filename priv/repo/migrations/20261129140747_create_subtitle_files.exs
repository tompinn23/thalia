defmodule Thalia.Repo.Migrations.CreateSubtitleFiles do
  use Ecto.Migration

  def change do
    create table(:subtitle_files) do
      add :file_id, references(:media_files, on_delete: :delete_all), null: false
      add :path, :string, null: false
      add :size_bytes, :integer, null: false
      add :mtime, :utc_datetime, null: false
      add :codec, :string, null: false
      add :language, :string
      add :title, :string
      add :default, :boolean, null: false
      add :forced, :boolean, null: false
    end

    create unique_index(:subtitle_files, [:file_id, :path])
  end
end

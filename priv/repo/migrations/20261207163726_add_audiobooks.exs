defmodule Thalia.Repo.Migrations.AddAudiobooks do
  use Ecto.Migration

  # Audiobook libraries: a book's people and series on its item, and each file's container
  # tags (title, album, artist, track ...), which audiobooks are organized by.
  def change do
    alter table(:items) do
      add :author, :string
      add :narrator, :string
      add :series, :string
      add :series_position, :float
    end

    alter table(:media_files) do
      add :tags, :map, null: false, default: %{}
    end
  end
end

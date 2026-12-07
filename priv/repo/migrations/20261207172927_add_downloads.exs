defmodule Thalia.Repo.Migrations.AddDownloads do
  use Ecto.Migration

  # Offline copies a user asked the server to make: a movie or episode as an MP4, an audiobook
  # as one M4B. The file is kept under <data_dir>/downloads until the download is deleted.
  def change do
    create table(:downloads, primary_key: false) do
      add :id, :binary_id, primary_key: true
      add :user_id, references(:users, on_delete: :delete_all), null: false
      add :item_id, references(:items, on_delete: :delete_all), null: false
      # The file it's made from; an audiobook's is its first part.
      add :file_id, references(:media_files, on_delete: :delete_all), null: false
      add :profile, :string, null: false
      add :audio_stream, :integer
      add :status, :string, null: false, default: "queued"
      add :progress, :float, null: false, default: 0.0
      add :size_bytes, :integer
      add :duration_ms, :integer
      add :error, :text
      add :path, :string
      add :started_at, :utc_datetime
      add :finished_at, :utc_datetime

      timestamps(type: :utc_datetime, inserted_at: :created_at)
    end

    create index(:downloads, [:user_id, :created_at])
    create index(:downloads, [:item_id])
    create index(:downloads, [:status])
  end
end

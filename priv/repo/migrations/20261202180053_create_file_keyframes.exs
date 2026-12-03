defmodule Thalia.Repo.Migrations.CreateFileKeyframes do
  use Ecto.Migration

  def change do
    create table(:file_keyframes, primary_key: false) do
      add :file_id, references(:media_files, on_delete: :delete_all), primary_key: true
      add :stream_index, :integer, null: false, primary_key: true
      add :size_bytes, :integer, null: false
      add :mtime, :utc_datetime, null: false
      add :keyframes_ms, {:array, :integer}, null: false
    end
  end
end

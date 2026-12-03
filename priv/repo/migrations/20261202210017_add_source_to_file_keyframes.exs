defmodule Thalia.Repo.Migrations.AddSourceToFileKeyframes do
  use Ecto.Migration

  def change do
    alter table(:file_keyframes) do
      # Every row before this was read from the packets.
      add :source, :string, null: false, default: "packets"
    end
  end
end

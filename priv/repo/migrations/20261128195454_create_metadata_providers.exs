defmodule Thalia.Repo.Migrations.CreateMetadataProviders do
  use Ecto.Migration

  def change do
    create table(:metadata_providers) do
      add :kind, :string, null: false
      add :name, :string, null: false
      add :url, :string
      add :api_key, :string
      add :position, :integer, null: false
      add :enabled, :boolean, null: false, default: true

      timestamps(type: :utc_datetime)
    end

    # There is one local provider: it reads the NFOs next to every library's files.
    create unique_index(:metadata_providers, [:kind], where: "kind = 'local'")

    execute(
      """
      INSERT INTO metadata_providers (kind, name, position, enabled, inserted_at, updated_at)
      VALUES ('local', 'Local .nfo files', 0, 1,
              strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
      """,
      ""
    )
  end
end

defmodule Thalia.Repo.Migrations.AddRichMetadataToItemMetadata do
  use Ecto.Migration

  def change do
    alter table(:item_metadata) do
      add :content_rating, :string
      add :original_title, :string
      add :status, :string
      add :trailer_url, :string
      add :ratings, {:array, :map}, null: false, default: []
      add :people, {:array, :map}, null: false, default: []
    end

    # Stale for every chain, so the next scan's refresh fills the new fields in.
    execute("UPDATE item_metadata SET asked = '[]'", "")
  end
end

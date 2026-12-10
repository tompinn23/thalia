CREATE TABLE "item_metadata" (
  "item_id" INTEGER CONSTRAINT "item_metadata_item_id_fkey" REFERENCES "items"("id") ON DELETE CASCADE,
  "title" TEXT,
  "overview" TEXT,
  "genres" TEXT NOT NULL DEFAULT '[]',
  "rating" NUMERIC,
  "air_date" TEXT,
  "network" TEXT,
  "imdb_id" TEXT,
  "tmdb_id" TEXT,
  "tvdb_id" TEXT,
  "collection_id" TEXT,
  "collection_name" TEXT,
  "images" TEXT NOT NULL DEFAULT '{}',
  "sources" TEXT NOT NULL DEFAULT '[]',
  "asked" TEXT NOT NULL DEFAULT '[]',
  "fetched_at" TEXT NOT NULL,
  PRIMARY KEY ("item_id")
);

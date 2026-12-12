CREATE TABLE "items" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "library_id" INTEGER NOT NULL CONSTRAINT "items_library_id_fkey" REFERENCES "libraries"("id") ON DELETE CASCADE,
  "parent_id" INTEGER CONSTRAINT "items_parent_id_fkey" REFERENCES "items"("id") ON DELETE CASCADE,
  "key" TEXT NOT NULL,
  "type" TEXT NOT NULL,
  "title" TEXT NOT NULL,
  "sort_title" TEXT NOT NULL,
  "year" INTEGER,
  "season_number" INTEGER,
  "episode_number" INTEGER,
  "imdb_id" TEXT,
  "tmdb_id" TEXT,
  "tvdb_id" TEXT,
  "content_updated_at" TEXT,
  "added_at" TEXT NOT NULL,
  "updated_at" TEXT NOT NULL
);
CREATE UNIQUE INDEX "items_library_id_key_index" ON "items" ("library_id", "key");
CREATE INDEX "items_parent_id_index" ON "items" ("parent_id");
CREATE TABLE "item_files" (
  "item_id" INTEGER NOT NULL CONSTRAINT "item_files_item_id_fkey" REFERENCES "items"("id") ON DELETE CASCADE,
  "file_id" INTEGER NOT NULL CONSTRAINT "item_files_file_id_fkey" REFERENCES "media_files"("id") ON DELETE CASCADE,
  PRIMARY KEY ("item_id", "file_id")
);
CREATE INDEX "item_files_file_id_index" ON "item_files" ("file_id");

CREATE TABLE "media_files" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "library_id" INTEGER NOT NULL CONSTRAINT "media_files_library_id_fkey" REFERENCES "libraries"("id") ON DELETE CASCADE,
  "path" TEXT NOT NULL,
  "size_bytes" INTEGER NOT NULL,
  "mtime" TEXT NOT NULL,
  "container" TEXT,
  "duration_ms" INTEGER,
  "bit_rate" INTEGER,
  "probe_error" TEXT,
  "probe_version" INTEGER,
  "probed_at" TEXT,
  "streams" TEXT NOT NULL DEFAULT '[]',
  "added_at" TEXT NOT NULL,
  "updated_at" TEXT NOT NULL
);
CREATE INDEX "media_files_library_id_index" ON "media_files" ("library_id");
CREATE UNIQUE INDEX "media_files_path_index" ON "media_files" ("path");

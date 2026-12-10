CREATE TABLE "subtitle_files" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "file_id" INTEGER NOT NULL CONSTRAINT "subtitle_files_file_id_fkey" REFERENCES "media_files"("id") ON DELETE CASCADE,
  "path" TEXT NOT NULL,
  "size_bytes" INTEGER NOT NULL,
  "mtime" TEXT NOT NULL,
  "codec" TEXT NOT NULL,
  "language" TEXT,
  "title" TEXT,
  "default" INTEGER NOT NULL,
  "forced" INTEGER NOT NULL
);
CREATE UNIQUE INDEX "subtitle_files_file_id_path_index" ON "subtitle_files" ("file_id", "path");

CREATE TABLE "media_segments" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "file_id" INTEGER NOT NULL CONSTRAINT "media_segments_file_id_fkey" REFERENCES "media_files"("id") ON DELETE CASCADE,
  "type" TEXT NOT NULL,
  "start_ms" INTEGER NOT NULL,
  "end_ms" INTEGER NOT NULL,
  "source" TEXT NOT NULL,
  "confidence" NUMERIC NOT NULL,
  "created_at" TEXT NOT NULL
);
CREATE UNIQUE INDEX "media_segments_file_id_type_index" ON "media_segments" ("file_id", "type");
CREATE TABLE "segment_analysis" (
  "file_id" INTEGER CONSTRAINT "segment_analysis_file_id_fkey" REFERENCES "media_files"("id") ON DELETE CASCADE,
  "size_bytes" INTEGER NOT NULL,
  "mtime" TEXT NOT NULL,
  "version" INTEGER NOT NULL,
  "analyzed_at" TEXT NOT NULL,
  PRIMARY KEY ("file_id")
);

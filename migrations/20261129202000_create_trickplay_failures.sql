CREATE TABLE "trickplay_failures" (
  "file_id" INTEGER CONSTRAINT "trickplay_failures_file_id_fkey" REFERENCES "media_files"("id") ON DELETE CASCADE,
  "size_bytes" INTEGER NOT NULL,
  "mtime" TEXT NOT NULL,
  "message" TEXT NOT NULL,
  "failed_at" TEXT NOT NULL,
  PRIMARY KEY ("file_id")
);

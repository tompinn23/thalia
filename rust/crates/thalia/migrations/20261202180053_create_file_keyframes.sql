CREATE TABLE "file_keyframes" (
  "file_id" INTEGER CONSTRAINT "file_keyframes_file_id_fkey" REFERENCES "media_files"("id") ON DELETE CASCADE,
  "stream_index" INTEGER NOT NULL,
  "size_bytes" INTEGER NOT NULL,
  "mtime" TEXT NOT NULL,
  "keyframes_ms" TEXT NOT NULL,
  PRIMARY KEY ("file_id", "stream_index")
);

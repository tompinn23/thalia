CREATE TABLE "scans" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "library_id" INTEGER NOT NULL CONSTRAINT "scans_library_id_fkey" REFERENCES "libraries"("id") ON DELETE CASCADE,
  "status" TEXT NOT NULL,
  "queued_at" TEXT NOT NULL,
  "started_at" TEXT,
  "finished_at" TEXT,
  "files_found" INTEGER NOT NULL DEFAULT 0,
  "files_added" INTEGER NOT NULL DEFAULT 0,
  "files_updated" INTEGER NOT NULL DEFAULT 0,
  "files_unchanged" INTEGER NOT NULL DEFAULT 0,
  "files_removed" INTEGER NOT NULL DEFAULT 0,
  "files_failed" INTEGER NOT NULL DEFAULT 0,
  "keyframes_total" INTEGER NOT NULL DEFAULT 0,
  "keyframes_done" INTEGER NOT NULL DEFAULT 0,
  "error" TEXT
);
CREATE INDEX "scans_library_id_queued_at_index" ON "scans" ("library_id", "queued_at");

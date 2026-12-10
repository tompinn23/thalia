CREATE TABLE "libraries" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "name" TEXT NOT NULL,
  "type" TEXT NOT NULL,
  "naming" TEXT,
  "scan_interval_minutes" INTEGER,
  "auto_trickplay" INTEGER NOT NULL DEFAULT 0,
  "inserted_at" TEXT NOT NULL,
  "updated_at" TEXT NOT NULL
);
CREATE TABLE "library_roots" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "library_id" INTEGER NOT NULL CONSTRAINT "library_roots_library_id_fkey" REFERENCES "libraries"("id") ON DELETE CASCADE,
  "path" TEXT NOT NULL,
  "inserted_at" TEXT NOT NULL
);
CREATE INDEX "library_roots_library_id_index" ON "library_roots" ("library_id");
CREATE UNIQUE INDEX "library_roots_path_index" ON "library_roots" ("path");

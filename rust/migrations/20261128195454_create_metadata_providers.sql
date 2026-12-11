CREATE TABLE "metadata_providers" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "kind" TEXT NOT NULL,
  "name" TEXT NOT NULL,
  "url" TEXT,
  "api_key" TEXT,
  "position" INTEGER NOT NULL,
  "enabled" INTEGER NOT NULL DEFAULT 1,
  "inserted_at" TEXT NOT NULL,
  "updated_at" TEXT NOT NULL
);
CREATE UNIQUE INDEX "metadata_providers_kind_index" ON "metadata_providers" ("kind") WHERE kind = 'local';
INSERT INTO metadata_providers (kind, name, position, enabled, inserted_at, updated_at)
VALUES ('local', 'Local .nfo files', 0, 1,
        strftime('%Y-%m-%dT%H:%M:%SZ', 'now'), strftime('%Y-%m-%dT%H:%M:%SZ', 'now'));

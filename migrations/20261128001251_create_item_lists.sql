CREATE TABLE "item_lists" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "kind" TEXT NOT NULL,
  "owner_id" INTEGER CONSTRAINT "item_lists_owner_id_fkey" REFERENCES "users"("id") ON DELETE CASCADE,
  "name" TEXT NOT NULL,
  "overview" TEXT,
  "source" TEXT NOT NULL DEFAULT 'manual',
  "external_id" TEXT,
  "created_at" TEXT NOT NULL,
  "updated_at" TEXT NOT NULL
);
CREATE INDEX "item_lists_kind_owner_id_index" ON "item_lists" ("kind", "owner_id");
CREATE UNIQUE INDEX "item_lists_external_id_index" ON "item_lists" ("external_id");
CREATE TABLE "item_list_items" (
  "list_id" INTEGER NOT NULL CONSTRAINT "item_list_items_list_id_fkey" REFERENCES "item_lists"("id") ON DELETE CASCADE,
  "item_id" INTEGER NOT NULL CONSTRAINT "item_list_items_item_id_fkey" REFERENCES "items"("id") ON DELETE CASCADE,
  "position" INTEGER NOT NULL,
  "added_at" TEXT NOT NULL,
  PRIMARY KEY ("list_id", "item_id")
);
CREATE INDEX "item_list_items_item_id_index" ON "item_list_items" ("item_id");
CREATE INDEX "item_list_items_list_id_position_index" ON "item_list_items" ("list_id", "position");

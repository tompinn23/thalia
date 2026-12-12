CREATE TABLE "watch_states" (
  "user_id" INTEGER NOT NULL CONSTRAINT "watch_states_user_id_fkey" REFERENCES "users"("id") ON DELETE CASCADE,
  "item_id" INTEGER NOT NULL CONSTRAINT "watch_states_item_id_fkey" REFERENCES "items"("id") ON DELETE CASCADE,
  "position_ms" INTEGER NOT NULL DEFAULT 0,
  "played" INTEGER NOT NULL DEFAULT 0,
  "play_count" INTEGER NOT NULL DEFAULT 0,
  "last_played_at" TEXT,
  "updated_at" TEXT NOT NULL,
  PRIMARY KEY ("user_id", "item_id")
);
CREATE INDEX "watch_states_user_id_last_played_at_index" ON "watch_states" ("user_id", "last_played_at");
CREATE INDEX "watch_states_item_id_index" ON "watch_states" ("item_id");

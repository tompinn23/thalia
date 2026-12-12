-- What each account has saved to watch later: movies and shows.
CREATE TABLE "watchlist" (
  "user_id" INTEGER NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "item_id" INTEGER NOT NULL REFERENCES "items"("id") ON DELETE CASCADE,
  "added_at" TEXT NOT NULL,
  PRIMARY KEY ("user_id", "item_id")
);
CREATE INDEX "watchlist_item_id_index" ON "watchlist" ("item_id");

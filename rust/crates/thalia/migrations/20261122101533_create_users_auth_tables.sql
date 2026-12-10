CREATE TABLE "users" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "username" TEXT NOT NULL COLLATE NOCASE,
  "email" TEXT COLLATE NOCASE,
  "hashed_password" TEXT,
  "role" TEXT NOT NULL DEFAULT 'user',
  "disabled" INTEGER NOT NULL DEFAULT 0,
  "confirmed_at" TEXT,
  "inserted_at" TEXT NOT NULL,
  "updated_at" TEXT NOT NULL
);
CREATE UNIQUE INDEX "users_username_index" ON "users" ("username");
CREATE UNIQUE INDEX "users_email_index" ON "users" ("email");
CREATE TABLE "users_tokens" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "user_id" INTEGER NOT NULL CONSTRAINT "users_tokens_user_id_fkey" REFERENCES "users"("id") ON DELETE CASCADE,
  "token" BLOB NOT NULL,
  "context" TEXT NOT NULL,
  "sent_to" TEXT,
  "authenticated_at" TEXT,
  "inserted_at" TEXT NOT NULL
);
CREATE INDEX "users_tokens_user_id_index" ON "users_tokens" ("user_id");
CREATE UNIQUE INDEX "users_tokens_context_token_index" ON "users_tokens" ("context", "token");

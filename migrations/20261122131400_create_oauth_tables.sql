CREATE TABLE "oauth_clients" (
  "client_id" TEXT PRIMARY KEY,
  "name" TEXT NOT NULL,
  "redirect_uris" TEXT NOT NULL DEFAULT '[]',
  "scopes" TEXT NOT NULL DEFAULT '[]',
  "grant_types" TEXT NOT NULL DEFAULT '[]',
  "built_in" INTEGER NOT NULL DEFAULT 0,
  "inserted_at" TEXT NOT NULL,
  "updated_at" TEXT NOT NULL
);
CREATE TABLE "oauth_authorization_codes" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "code_hash" BLOB NOT NULL,
  "client_id" TEXT NOT NULL CONSTRAINT "oauth_authorization_codes_client_id_fkey" REFERENCES "oauth_clients"("client_id") ON DELETE CASCADE,
  "user_id" INTEGER NOT NULL CONSTRAINT "oauth_authorization_codes_user_id_fkey" REFERENCES "users"("id") ON DELETE CASCADE,
  "redirect_uri" TEXT NOT NULL,
  "code_challenge" TEXT NOT NULL,
  "scopes" TEXT NOT NULL DEFAULT '[]',
  "nonce" TEXT,
  "auth_time" TEXT NOT NULL,
  "expires_at" TEXT NOT NULL,
  "used_at" TEXT,
  "family_id" TEXT,
  "inserted_at" TEXT NOT NULL
);
CREATE UNIQUE INDEX "oauth_authorization_codes_code_hash_index" ON "oauth_authorization_codes" ("code_hash");
CREATE INDEX "oauth_authorization_codes_user_id_index" ON "oauth_authorization_codes" ("user_id");
CREATE TABLE "oauth_device_codes" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "device_code_hash" BLOB NOT NULL,
  "user_code" TEXT NOT NULL,
  "client_id" TEXT NOT NULL CONSTRAINT "oauth_device_codes_client_id_fkey" REFERENCES "oauth_clients"("client_id") ON DELETE CASCADE,
  "scopes" TEXT NOT NULL DEFAULT '[]',
  "status" TEXT NOT NULL DEFAULT 'pending',
  "user_id" INTEGER CONSTRAINT "oauth_device_codes_user_id_fkey" REFERENCES "users"("id") ON DELETE CASCADE,
  "auth_time" TEXT,
  "interval" INTEGER NOT NULL DEFAULT 5,
  "last_polled_at" TEXT,
  "expires_at" TEXT NOT NULL,
  "used_at" TEXT,
  "inserted_at" TEXT NOT NULL,
  "updated_at" TEXT NOT NULL
);
CREATE UNIQUE INDEX "oauth_device_codes_device_code_hash_index" ON "oauth_device_codes" ("device_code_hash");
CREATE UNIQUE INDEX "oauth_device_codes_user_code_index" ON "oauth_device_codes" ("user_code");
CREATE TABLE "oauth_refresh_tokens" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "token_hash" BLOB NOT NULL,
  "family_id" TEXT NOT NULL,
  "client_id" TEXT NOT NULL CONSTRAINT "oauth_refresh_tokens_client_id_fkey" REFERENCES "oauth_clients"("client_id") ON DELETE CASCADE,
  "user_id" INTEGER NOT NULL CONSTRAINT "oauth_refresh_tokens_user_id_fkey" REFERENCES "users"("id") ON DELETE CASCADE,
  "scopes" TEXT NOT NULL DEFAULT '[]',
  "auth_time" TEXT NOT NULL,
  "user_agent" TEXT,
  "last_used_at" TEXT,
  "expires_at" TEXT NOT NULL,
  "replaced_at" TEXT,
  "revoked_at" TEXT,
  "inserted_at" TEXT NOT NULL
);
CREATE UNIQUE INDEX "oauth_refresh_tokens_token_hash_index" ON "oauth_refresh_tokens" ("token_hash");
CREATE INDEX "oauth_refresh_tokens_family_id_index" ON "oauth_refresh_tokens" ("family_id");
CREATE INDEX "oauth_refresh_tokens_user_id_index" ON "oauth_refresh_tokens" ("user_id");
CREATE TABLE "signing_keys" (
  "kid" TEXT PRIMARY KEY,
  "use" TEXT NOT NULL,
  "alg" TEXT NOT NULL DEFAULT 'RS256',
  "private_jwk" TEXT NOT NULL,
  "activates_at" TEXT NOT NULL,
  "retired_at" TEXT,
  "inserted_at" TEXT NOT NULL
);
CREATE INDEX "signing_keys_use_index" ON "signing_keys" ("use");
CREATE TABLE "audit_events" (
  "id" INTEGER PRIMARY KEY AUTOINCREMENT,
  "type" TEXT NOT NULL,
  "user_id" INTEGER CONSTRAINT "audit_events_user_id_fkey" REFERENCES "users"("id") ON DELETE SET NULL,
  "username" TEXT,
  "actor_id" INTEGER CONSTRAINT "audit_events_actor_id_fkey" REFERENCES "users"("id") ON DELETE SET NULL,
  "client_id" TEXT,
  "ip" TEXT,
  "detail" TEXT,
  "inserted_at" TEXT NOT NULL
);
CREATE INDEX "audit_events_inserted_at_index" ON "audit_events" ("inserted_at");
CREATE INDEX "audit_events_user_id_index" ON "audit_events" ("user_id");

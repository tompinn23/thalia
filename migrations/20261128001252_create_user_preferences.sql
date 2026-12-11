CREATE TABLE "user_preferences" (
  "user_id" INTEGER NOT NULL CONSTRAINT "user_preferences_user_id_fkey" REFERENCES "users"("id") ON DELETE CASCADE,
  "audio_languages" TEXT NOT NULL DEFAULT '[]',
  "subtitle_languages" TEXT NOT NULL DEFAULT '[]',
  "subtitle_mode" TEXT NOT NULL DEFAULT 'off',
  PRIMARY KEY ("user_id")
);

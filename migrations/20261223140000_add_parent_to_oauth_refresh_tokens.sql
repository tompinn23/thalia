-- The token each refresh token was given for; none for a sign-in's first. A token can be used again
-- until one it was replaced with has been. Until now each was replaced once, by the family's next.
ALTER TABLE "oauth_refresh_tokens" ADD COLUMN "parent_id" INTEGER;
UPDATE "oauth_refresh_tokens" SET "parent_id" = (
  SELECT max("earlier"."id") FROM "oauth_refresh_tokens" "earlier"
  WHERE "earlier"."family_id" = "oauth_refresh_tokens"."family_id"
    AND "earlier"."id" < "oauth_refresh_tokens"."id"
);

ALTER TABLE "item_metadata" ADD COLUMN "content_rating" TEXT;
ALTER TABLE "item_metadata" ADD COLUMN "original_title" TEXT;
ALTER TABLE "item_metadata" ADD COLUMN "status" TEXT;
ALTER TABLE "item_metadata" ADD COLUMN "trailer_url" TEXT;
ALTER TABLE "item_metadata" ADD COLUMN "ratings" TEXT NOT NULL DEFAULT '[]';
ALTER TABLE "item_metadata" ADD COLUMN "people" TEXT NOT NULL DEFAULT '[]';
UPDATE item_metadata SET asked = '[]';

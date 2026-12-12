-- fanart.tv is no longer a layer of the chain but a setting of its own: keep one row,
-- preferring one that is switched on.
DELETE FROM metadata_providers
WHERE kind = 'fanart'
  AND id <> (SELECT id FROM metadata_providers WHERE kind = 'fanart'
             ORDER BY enabled DESC, position, id LIMIT 1);
CREATE UNIQUE INDEX "metadata_providers_fanart_index" ON "metadata_providers" ("kind") WHERE kind = 'fanart';

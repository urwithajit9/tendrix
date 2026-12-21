-- What each hub last said about itself (spec 06 §6.7, HUB-063).
--
-- Columns rather than `event` rows: a hub repeats every zone's state each
-- minute, and `event` is kept while the site exists. Null means the hub has
-- never said, which the API reports as unknown.

alter table zone add column state  jsonb;
alter table site add column safety jsonb;

-- What the last resource sample measured, kept on the row so every list shows it.
ALTER TABLE activities ADD COLUMN cpu_permille INTEGER;
ALTER TABLE activities ADD COLUMN rss_bytes INTEGER;
-- TCP ports the activity's processes listen on, as JSON.
ALTER TABLE activities ADD COLUMN listening_ports TEXT;

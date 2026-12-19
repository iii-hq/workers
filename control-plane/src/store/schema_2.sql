-- What the last resource sample measured, kept on the row so every list shows it.
ALTER TABLE activities ADD COLUMN cpu_permille INTEGER;
ALTER TABLE activities ADD COLUMN rss_bytes INTEGER;
-- TCP ports the activity's processes listen on, as JSON.
ALTER TABLE activities ADD COLUMN listening_ports TEXT;
-- The work iii cloud started on this machine (§7.11): the order's id on the activity it made.
ALTER TABLE activities ADD COLUMN work_id TEXT;
-- The audit of what iii cloud asked: the activity a started work became.
ALTER TABLE remote_commands ADD COLUMN activity_id TEXT;

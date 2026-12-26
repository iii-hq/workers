-- Where the work came from (company view §1.1): written by the provider of a root,
-- read through the root for every child. The ref is an opaque id and never leaves the machine.
ALTER TABLE activities ADD COLUMN started_from TEXT;
ALTER TABLE activities ADD COLUMN started_from_ref TEXT;
-- A conversation's scope (§2): granted only by the person through chat::open, or by
-- iii cloud's chat (§3). The key is the session's activity id, known before the session exists.
-- `focus_activity_id` is the activity an `activity` conversation is about.
CREATE TABLE chat_scopes (activity_id TEXT PRIMARY KEY, scope TEXT NOT NULL, project_id TEXT,
  focus_activity_id TEXT, created_by TEXT NOT NULL, created_at INTEGER NOT NULL);
-- Channels that carry "needs you" (§1.7): who the person is in each, and every delivery.
CREATE TABLE channel_bindings (channel TEXT PRIMARY KEY, sender_id TEXT NOT NULL, label TEXT,
  paired_at INTEGER NOT NULL);
CREATE TABLE channel_deliveries (item_id TEXT NOT NULL, channel TEXT NOT NULL, item_ref TEXT NOT NULL,
  state TEXT NOT NULL, at INTEGER NOT NULL, error TEXT, PRIMARY KEY (item_id, channel));
CREATE UNIQUE INDEX channel_deliveries_ref ON channel_deliveries (item_ref);
-- The person's browsers that may read the chat through iii cloud (§3.1): the list comes
-- from iii cloud, the block is this machine's. `seq` numbers the frames sealed to each.
CREATE TABLE chat_keys (id TEXT PRIMARY KEY, public_key TEXT NOT NULL, label TEXT,
  created_at INTEGER, blocked_at INTEGER, seq INTEGER NOT NULL DEFAULT 0);
-- Who looks at which conversation (§3.4): only while a watch lasts are frames sealed.
CREATE TABLE chat_watches (key_id TEXT NOT NULL, conversation TEXT NOT NULL, cursor TEXT,
  expires_at INTEGER NOT NULL, PRIMARY KEY (key_id, conversation));
-- The chat requests already opened (§3.6), kept a day against replay.
CREATE TABLE chat_seen (msg_id TEXT PRIMARY KEY, key_id TEXT NOT NULL, at INTEGER NOT NULL);

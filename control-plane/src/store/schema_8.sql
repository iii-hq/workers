-- What the person started, until they open it or dismiss it ("Just started", 5.4).
CREATE TABLE started_work (
    activity_id TEXT PRIMARY KEY,
    started_at INTEGER NOT NULL,
    -- When it left the list. Null: it is still on it.
    opened_at INTEGER
);

-- The items an agent of the person's conversation read with `attention::list` (5.7.2): ids and
-- kinds only, so the message that listed them can carry them as cards.
CREATE TABLE chat_listed (
    conversation TEXT NOT NULL,
    at INTEGER NOT NULL,
    item_id TEXT NOT NULL,
    kind TEXT NOT NULL
);
CREATE INDEX chat_listed_conversation ON chat_listed (conversation, at)

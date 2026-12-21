-- Messages addressed to the person (stage 4, D80-D87): a thread per conversation of a channel,
-- the messages the control plane keeps for 30 days after the thread ends, and the conversations
-- the person moved to a project.
CREATE TABLE message_threads (
    -- The id of the thread's activity (provider `messages`, kind `message.thread`).
    id TEXT PRIMARY KEY,
    channel TEXT NOT NULL,
    channel_label TEXT NOT NULL,
    account TEXT,
    thread_ref TEXT NOT NULL,
    project_id TEXT,
    -- How the project was found: {"by": "route"|"ticket"|"repo"|"name"|"agent", "ref"?}. Null: not yet.
    linked_by TEXT,
    why TEXT,
    place TEXT,
    sender_label TEXT NOT NULL DEFAULT '',
    context TEXT,
    brief TEXT,
    brief_state TEXT,
    brief_session TEXT,
    brief_turn TEXT,
    draft TEXT,
    draft_state TEXT,
    draft_turn TEXT,
    -- What the finished draft turn does: `draft` (shows it) or `send` (sends it, as the agent).
    draft_mode TEXT,
    -- Who asked for it (an Authority), to sign the item's closing.
    draft_by TEXT,
    opened_at INTEGER NOT NULL,
    last_at INTEGER NOT NULL,
    ended_at INTEGER,
    -- What the channel's answer goes out as (`person`, `bot`, `number`), as its manifest said.
    sends_as TEXT,
    -- The newest message a dismissed item covered: the next item starts after it.
    handled_seq INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX message_threads_ref ON message_threads (channel, thread_ref);
CREATE INDEX message_threads_session ON message_threads (brief_session);

CREATE TABLE messages (
    thread_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    message_ref TEXT,
    from_id TEXT NOT NULL DEFAULT '',
    from_label TEXT NOT NULL DEFAULT '',
    -- contact | person | agent
    role TEXT NOT NULL,
    text TEXT NOT NULL,
    attachments TEXT,
    at INTEGER NOT NULL,
    -- Where the person (or their agent) answered: the channel's id, `console` or `cloud`.
    by TEXT,
    PRIMARY KEY (thread_id, seq)
);
CREATE UNIQUE INDEX messages_ref ON messages (thread_id, message_ref) WHERE message_ref IS NOT NULL;

CREATE TABLE message_routes (
    channel TEXT NOT NULL,
    key TEXT NOT NULL,
    -- Null: the person said the conversation is not about a project.
    project_id TEXT,
    set_at INTEGER NOT NULL,
    PRIMARY KEY (channel, key)
)

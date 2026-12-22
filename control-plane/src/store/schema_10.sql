-- A draft answers what was there when it was asked for (D-69). The ones of before were kept after
-- they were sent, and when another message came: only the one of a conversation with a single
-- message is surely of the question that is open. The text can be asked for again.
UPDATE message_threads
SET draft = NULL, draft_state = NULL, draft_turn = NULL, draft_mode = NULL, draft_by = NULL
WHERE draft_state = 'ready' AND (SELECT COUNT(*) FROM messages m WHERE m.thread_id = message_threads.id) > 1

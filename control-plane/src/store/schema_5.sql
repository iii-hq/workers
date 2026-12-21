-- What the person's conversations did (company view §3.3 `results`): one row for each action a
-- conversation took, in words and with where it shows; the sealed chat adds them to the agent's
-- message that made the call. Gone with the conversation's activity.
CREATE TABLE chat_results (conversation TEXT NOT NULL, at INTEGER NOT NULL, function_id TEXT NOT NULL,
  ok INTEGER NOT NULL, text TEXT NOT NULL, target TEXT);
CREATE INDEX chat_results_at ON chat_results (conversation, at);

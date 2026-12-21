-- The gateway's word for what an action did (A17, A21 d): `preview` and `awaiting_approval`
-- changed nothing yet and are no failure; iii cloud's chat draws them as a neutral card.
ALTER TABLE chat_results ADD COLUMN status TEXT

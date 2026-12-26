-- What the machine said about a command of iii cloud, beside the reason code.
ALTER TABLE remote_commands ADD COLUMN detail TEXT;
-- Events reach the control plane out of order: what was applied beyond the
-- contiguous `last_seq`, the order each attention item stands at, and the
-- clears that came before their sets.
ALTER TABLE providers ADD COLUMN beyond TEXT;
ALTER TABLE attention ADD COLUMN seq INTEGER;
ALTER TABLE attention ADD COLUMN seq_instance INTEGER;
CREATE TABLE attention_tombstones (id TEXT PRIMARY KEY, seq_instance INTEGER, seq INTEGER);

-- What a held call would delete, counted when it was asked and never again. Apart from `attention`,
-- which a provider writes whole at any time.
CREATE TABLE asked (item_id TEXT PRIMARY KEY, counted TEXT NOT NULL) WITHOUT ROWID

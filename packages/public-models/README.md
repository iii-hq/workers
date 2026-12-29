# Public models

`models.json` has models anybody can read about, by id. It isn't all of them. A worker that makes something people hand on names these and
no other: an account can list a model that isn't public yet, and a local one can have a name somebody chose. A model that
is missing here is counted and not named, so add it once its provider has announced it.

An id is looked up in this order:

1. What stands before its last `::` goes, then what stands before its last `/`.
2. Everything from the first `[` on goes (`[1m]`).
3. A release date at its end goes: a dash and eight digits (`-20251001`).
4. Capitals become small. In an id that then starts with `claude-`, a dot becomes a dash: some providers write
   `claude-opus-5.5`.
5. If it isn't found, one effort at its end goes too: `-minimal`, `-low`, `-medium`, `-high`, `-xhigh` or `-max`.

`cases.json` has ids and what they are found as. Every worker that reads the list runs them.

Read by [`usage`](../../usage).

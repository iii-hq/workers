# context-manager

Each point: what it is for, the smallest example, what stands in for it now.

1. **An own channel whose reader ends.** `channel()` makes one, but only the call that made it can read it, or a `spawn` that it
   waits for. When a provider says nothing more and the time is over, nothing in `learn` says how that reading ends: a call
   could hang. Wanted: `c.reader.take(ms): T?`, or `c.reader.close()`. Now: `engine::channels::create` as before, and the worker
   calls its own `context::hear-summary(from: Stream<String>)` with the other end.
2. **Giving up calls after a time**: `within(ms) { .. }` around the whole summary, which cancels the call that runs. Now: each
   call gets the time that is left, and the router goes on for nobody.
3. **A folder that moves with its setting.** `folder(setting "lease_dir")` is decided at the start, and knows no `~/`.
4. **A stored setting that does not fit ends the worker**, and unknown fields are refused: as 1 and 3 of approval-gate.md.
   Now: `misfit` in `start()`. A reload does not do it.
5. **The first settings from a file**: as 5 of approval-gate.md.
7. **The fields of a variant as one value.** `m ?> { User(u) => User { ..u, content } }` is not possible, so `Message` is a
   record with the fields of all roles, and the schema of the answers is less exact.
8. **The id of a function under another name** than `functions:`, for `context-manager::ui-content` as the target of an
   observer. `export fn x as "other::id"` becomes `context::other::id`.
9. **A fault of `iiic test`**: a stand-in that writes to a stream that the same worker reads makes the test process turn
   for ever from about the sixth order on. It needs `tests/flow.iii`, "a summary takes the place of the head", with
   `--orders=20`. Now: `--orders=1`. Also, closing a stream before its reader has asked is not told to the reader there.

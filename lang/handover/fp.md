# fp: what the language lacks

Nothing blocks this worker.

1. **Hide a parameter from the published schema.** `fs_scope` of `fp::pipe` and `fp::batch` is stamped by the harness, and no
   model should read of it. Smallest example: `export fn pipe(through: Step[], fs_scope: Json? hidden)`. In the meantime it is
   published, with a line that says who writes it.
2. (Solved: an observer that a setting turns on and off.)
3. **A limit for `at_once`.** `calls.at_once(f, most: 4)`. In the meantime the calls are dealt out to lanes, and a slow one holds
   up the others of its lane.

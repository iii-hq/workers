# What secrets needs

Nothing blocks it any more.

Of the language:

1. **`env(name)` with a name of the run time**: `env_of(name): String?`. `from_process` in `src/envfile.iii` stands for it and
   gives nothing, so `env://NAME` has no fallback to the worker's own environment.
2. **Hearing that a file changed**, also one that is not there yet or is replaced: `file.changes()`. Meanwhile it looks each second.
3. **Wiping**: bytes that are overwritten when nobody has them any more, and `env` entries that are removed once read.
4. **A folder that moves with its setting.**
5. **JSON in a readable layout** that keeps the order of fields: `json.pretty()`. `spread` in `src/vault.iii` does it.
6. Where a JSON text is wrong: the line.

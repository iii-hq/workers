# What memory-consolidate needs of the language

Nothing blocks it.

1. **Compiler fault: a rule of a type does not count for a list that is read by itself.**
   ```iii
   type Count = Int where it >= 0
   const j: Json = [-1]
   expect j.read<Count[]>() == None      // it gives [-1]
   ```
   In a field of a record it does count. Meanwhile `read_judgement` in `src/judge.iii` looks at the numbers.
2. **`{a: 1}` and `<html>` are taken as JSON** by `text.json()`. What a model says must be strict, or garbage passes for an
   answer. Wanted: `text.json(strict: true)`. Meanwhile `json_in` in `src/json.iii`.
3. **`with memory::list = ..` needs the function in `mesh/`**: point 8 of `approval-gate.md`. `tests/run.sh` tests a copy.
4. **What became of an observer**: point 6 of `approval-gate.md`, for the log line about the heartbeat.
5. **The defaults of `config` as a value.** `defaults()` in `src/settings.iii` says them a second time, for strict settings
   (point 1 of `approval-gate.md`).
6. Look-ahead in a pattern, for the `!` of `!=`. There is a way around it here.

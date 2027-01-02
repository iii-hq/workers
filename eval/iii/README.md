# eval in iii

The session monitor of `../`, with the same functions, records, state keys, texts and events. What each function does is in
`../README.md`. `sh build.sh` puts the console page of `../ui` into the program.

## Not there yet

- **`eval::start-validation`** ends with `e2e_unavailable: ..` once the commits are known: iii can not read or write the YAML of a
  stack. All else of it is written: the checks before, the row, the start of both executions, and the sweep that attaches them.
  `stack_yaml` in `src/commits.iii` stands for it.
- **`eval::reproduce`** ends with `reproduce_unavailable: ..` once the request would be rebuilt, also with `dry_run`. Only the
  Harness knows how it makes its window from a session, and it has no function for that. `harness_window` in `src/rebuild.iii`
  stands for it. The edits, the samples, the signals, the cost and the count of tokens are written, but never ran as a whole.
- The command line (`--url`, `--manifest`) and `capture`, a dry run for the example `replay`.

## What differs

- `git` runs in the `shell` worker, for a minute at most, and with the limits of that worker.
- The observers of finished turns and of the clock begin with the worker, not after the recovery at the start.
- `eval::config` asks the engine (`engine::observers::list`) whether the observer of finished turns is active. The engine does not
  say which of several `eval` workers of the same engine a row belongs to, so with two of them the first row counts.
- The namespace of the Harness beside it comes from `III_NAMESPACE`, and is `default` without.
- An assistant message counts as unreadable when its content is no list of blocks, or a call in it has no id or name. Other fields
  that the Harness would refuse are not looked at.
- A payload that was sent as a text with more text after the JSON object is compared as that text, without the marks that the
  Harness gives it.
- The words that tell why an argument, an answer or a stored value can not be read are those of iii.
- `eval::start-validation` has no schema for its answer, which is either a review or the two commits.

Checked and tested with `iiic` only. It has not run with an engine, a Harness, a judge or the E2E.

# opengantry, in iii

The governance worker written in the iii language: the gate in front of a governed port, the leases, the verdict tokens and the two hooks
for registrations. It reads and writes the same `.gitagent/leases.json`, and takes the same tokens and keyring.

## What is not there yet

- **`gantry::verify` has no verdict.** It takes `git` and the gate command of the mission, and the language can't run a program yet.
  It checks the repository, the manifest and the mission, and then it fails. Nothing ever counts as verified, and
  `gantry::on-verdict` tells only that too many verifies run at once. Of the kernel's phases, none is written: proof by git,
  interrogation, gate, defensive guard, KPI and trace.
- **Missions in YAML**, and Markdown missions with YAML at the start. The library has no reader for YAML and no check against a JSON
  Schema. A call that belongs to such a mission is refused: `SCOPE_LOAD_FAILED`, or `VERDICT_CLAIMS_FAILED` for a promote.
  Missions in Markdown work.
- Identical verifies that run at once don't share one run. At most 32 run, as before.

So for now keep the original in front of a port that needs verdicts.

## What differs

- The lease file is read anew for each call. One that was repaired counts at once, without a restart.
- A lock that another process left is taken away after 30 s. The original also takes it away when that process is gone.
- `GANTRY_III_LEASE_STORE`, `GANTRY_VERDICT_KEYRING` and `context.worktree_path` must be absolute paths (the keyring may start with `~/`).
- When a lease can't be given back after a call, that is in the log. In the original it takes the place of the answer.
- A manifest whose roots or zones hold something other than texts is refused.
- The functions that had no description have one. The lease file is written in one line.
- `OTEL_ENABLED` belongs to the language.

# eval

Finds where the Harness wastes or fails in real E2E campaigns, fixes the pattern with Claude Code
in a git worktree, proves the fix with a controlled before/after E2E and opens the PR.
Behavior: [SPECIFICATION.md](SPECIFICATION.md). Wire contract: `ui/src/types.ts` and `src/types.rs`.

- Data: `EVAL_DATA_DIR` (default `~/.local/share/iii/eval`), JSON files, atomic writes.
- Reads GitHub only through `gh` (`EVAL_GH_BIN` overrides the binary); fixes run `fix.claude_bin`.
- `EVAL_POLL_SECS` (default 30) is the proof polling interval.
- Functions: `eval::config`, `configure`, `ingest`, `runs::list`, `runs::case`,
  `opportunities::{list,get,dismiss,restore}`, `fixes::{start,list,get,cancel,retry,open-pr}`.
- Tests: `cargo test` (the fix flow runs with fake `claude` and `gh`, needs `git` and `python3`).

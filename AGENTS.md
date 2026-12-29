# Agent instructions

## Pull requests and CI

CI runs on every push to a pull request, and all of iii-hq shares the same runners. Most of its minutes used to go to commits that were not the branch's last.

- **Open the pull request as a draft**: `gh pr create --draft`. A draft runs only the light checks: scripts, terminology, worker validation.
- **Commit locally as often as you like; push at milestones**, not after every commit.
- **Before a push, test what you changed on your machine.** In a Rust worker's folder: `cargo fmt --all -- --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings` and `cargo test --locked --all-features`. The other languages are in [Testing and CI](docs/architecture/testing-and-ci.md#language-jobs).
- **When the work is done, `gh pr ready`** starts the full suite. Every push after that runs it again, so for another long round of changes go back to draft first: `gh pr ready --undo`.
- **Merge only after the run that `gh pr ready` started passed.** A draft is green because its heavy jobs were skipped, and re-running a draft's run repeats the light checks alone.
- **The E2E suites with live models spend LLM tokens** and run only when the label `e2e` is put on the pull request: `gh pr edit --add-label e2e`. Ask for them once, at the end, when the change touches how the agent behaves. To run them again, remove the label and add it back.

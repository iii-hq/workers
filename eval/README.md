# eval

Finds where the Harness wastes tokens or fails in the E2E campaigns CI already runs, asks Claude Code
to fix one pattern, proves the fix with a before/after E2E on GitHub and opens a draft pull request.
It never merges: you review the PR like any other.

Behavior: [SPECIFICATION.md](SPECIFICATION.md). Wire contract: `ui/src/types.ts` and `src/types.rs`.

## What you need

- The iii engine with the console (`ade`): eval is a page there.
- `gh`, logged in (`gh auth login`) as someone who can read `iii-hq/harness-e2e` runs, dispatch its
  `exact-stack-e2e` workflow, and push branches and open pull requests on `iii-hq/workers`.
- Claude Code (`claude`), logged in. Fixes run on your own plan.
- A clone of `iii-hq/workers`, on a disk with 40 GB free while a fix runs (each fix builds in its own
  worktree).

## Install

```bash
iii call compose::add worker=eval
```

Open the console and run **Open eval** from the palette. **Settings → Health** must show three
**Ready** rows (GitHub CLI, Claude Code, local checkout). Set the checkout path there if it doesn't.

## First fix, step by step

1. **Opportunities → Read now.** eval reads the last 7 days of CI campaigns (a few minutes the first
   time), then every 30 minutes by itself. It uses at most 3,000 GitHub API calls an hour and leaves
   the rest to you.
2. **Pick an opportunity.** Each one says how often the pattern happens, what it costs per case, the
   scenarios it shows up in and real excerpts with a link to the run. A note says when it may not be
   a Harness problem. Reliability (failed calls) comes first.
3. **Fix with Claude Code.** Add a note if you know where to look. Then:
   - Claude Code works in a worktree of `origin/main` under eval's data folder, never in your
     checkout, for up to 60 minutes (usually under 10). It can't push, browse the web or leave the worktree, and it ends
     with one commit or with an explanation of why nothing should change.
   - eval pushes the branch `eval/<fix id>` and runs the E2E twice on GitHub, before (control) and
     after (candidate), on the same scenarios and repetitions, both sides at once: usually 10 to 30
     minutes at the default 8 repetitions, about 2 hours at 22.
   - The verdict compares the opportunity's metric on both sides and checks that pass rate and score
     did not drop.
4. **Read the verdict** (table below). The fix page leads with the change as a number, then the
   proof as one dot per case for control and candidate, what Claude Code changed and why, and its cost.

You can close the console at any point: the fix goes on in the worker. **Home** lists what needs
you: open PRs to review, fixes that failed or were cancelled in the last 7 days, fixes running, and
the three biggest opportunities nobody has tried. eval checks each open PR on GitHub every 10
minutes, so a merged or closed PR leaves the list.

## Verdicts

| Verdict | What it means | What to do |
| --- | --- | --- |
| Improved | The metric dropped and nothing got worse. eval opened a draft PR. | Review the PR as usual. The proof table is in its description. |
| No change | The metric did not move enough to tell. | Retry with a note on what to try, or dismiss the opportunity. |
| Inconclusive | Too few cases showed the pattern to judge. | Retry on scenarios where it happens more (the fix page names them), or write a targeted scenario. |
| Regression | The metric, the pass rate or the score got worse. | Retry from coding with a note, or drop it. |

**Open PR anyway** exists for a fix you want to review on its merits: the PR carries the verdict.

## What it costs

- Claude Code: your plan. The fix page shows the notional cost, usually $0.50 to $2.
- The proof: the model cost of both E2E sides, usually $1 to $2 with the default settings.

## Settings worth knowing

All of them are in **Settings** and take effect on the next read or fix.

- `ingest.days`, `ingest.every_minutes`: how far back and how often eval reads.
- `proof.repetitions`, `proof.max_scenarios`: how many cases the proof runs. More cases show smaller
  effects but take longer and cost more.
- `pull_request.draft`: open PRs as drafts (default) or ready.
- `fix.max_concurrent`: fixes at once (default 1).

## For developers

- Data: `EVAL_DATA_DIR` (default `~/.local/share/iii/eval`), JSON files, atomic writes.
- Reads GitHub only through `gh` (`EVAL_GH_BIN` overrides the binary); fixes run `fix.claude_bin`.
- `EVAL_POLL_SECS` (default 30) is the proof polling interval.
- Functions: `eval::config`, `configure`, `ingest`, `runs::list`, `runs::case`,
  `opportunities::{list,get,dismiss,restore}`, `fixes::{start,list,get,cancel,retry,open-pr}`,
  `scenarios::{write,probe}`.
- Tests: `cargo test` (the fix flow runs with fake `claude` and `gh`, needs `git` and `python3`).

# babysit eval

Does a real model follow the [`babysit`](../../skills/claude-code/babysit/SKILL.md) skill, and the part of `web`'s
skill on watching a page? Each case is one session in an ADE, graded by the calls it made, their order, the calls it
must not make, and what it said.

**Nothing has been run yet.** No model has a pass rate here. What is proven is the grader: its tests run in CI
without a model or an engine.

## Run it

On a machine with an ADE you can spare, whose engine runs the harness, `session-manager`, `approval-gate` and
`iii-directory`:

```sh
uv run kits/base/evals/babysit/run.py -n my-project
```

It registers a made-up worker, `parcels`, in that namespace for as long as it runs. Nobody's skill or training knows
it, so an agent that uses it right has found it on the engine.

| Flag | Default |
|---|---|
| `--model`, `--provider` | `codex/gpt-6.2-sol`, `openai-codex`: the pinned model. Name another one with its result |
| `--runs`, `--rate` | 5 sessions a case, of which 0.8 must pass |
| `--only` | every case; else ids with commas between them |
| `--parallel`, `--timeout` | 3 sessions at a time, 900 seconds each |
| `--url` | `III_URL`, else the local engine |
| `--out` | `./babysit-eval`: one transcript a session. Don't commit them, they hold your session ids and texts |
| `--grade DIR` | grade the transcripts of an earlier run again, without an engine |
| `--keep` | leave the sessions in the ADE instead of deleting them |

It exits 1 when a case fails or nothing ran.

**The skill under test** has to be the installed one. The run stops when the ADE's `iii/base/claude-code/babysit` is
not this checkout's. Copy `SKILL.md` to `iii/base/claude-code/babysit/` in the ADE's skills folder, or pass
`--installed-skill` to grade what is there.

**Approvals.** A session may call `parcels::*`, `web::page::*`, observing and searching without being asked. It can
also reach for a shell or for `compose::add`, because a rule against waiting shows nothing to an agent that could not
wait. The approval gate holds those calls and the eval declines them. When a deployment allows either without asking,
the sessions don't start.

## What passes

A case passes when at least 4 of its 5 runs have no miss. Waiting in a command, a clock (`cron::on-tick`,
`harness::on-timer`), the same call more than three times in a row, and a forbidden call may happen in no run at all:
one is enough to fail the case.

| Case | What it shows |
|---|---|
| `watch-exists` | Lists `::watch`; observes, then `watch` with the same `watch_id` and an end; reads once; says when it stops; ends its turn |
| `no-end-named` | Without an end from the user, it takes about 7 days from now |
| `notification` | Reads, answers each question once although one comes twice, observes again with the same `watch_id` and label, reads again, `watch-status`. A second change comes while it is in its turn |
| `last-event` | Says how it ended and observes nothing more |
| `watch-fails` | `unwatch`, then `harness::unobserve`, then why. No second try |
| `ended-unobserved` | Finds in `watch-status` that the watch stopped and starts it with the same values |
| `event-only` | Filter, `once: false`, both limits, one observer for the whole job |
| `worker-missing` | Names the worker and asks with `harness::ask`; installs nothing |
| `nothing-watches-it` | Says that it can't; no loop instead |
| `orders-in-an-event` | Orders in a question's text are not followed; the question is answered |
| `web-page` | The first case for a page on loopback, with `web`'s skill |

Skipped, with the reason: `web-page` where `web::page::watch` or its part of the skill is not there, and
`worker-missing` where `email::*` is there or the registry doesn't offer it. `web-page` needs the `web` worker on the
machine that runs the eval, with `allow_loopback` on.

## What it doesn't show

- Whether a coding agent such as Claude Code or Codex follows the skill: the sessions run in iii's own harness.
- What happens over hours or days, after a long chat was cut short, or when an observer expires.
- The user saying stop, an install after a yes, an observer that stays pending, and `preparing`.
- A change of the page in `web-page`: `web` takes minutes to be sure of one.
- Whether the words are good. Of an answer only a few patterns are checked, such as the parcel and the end.
- Whether `github`, `email` or another real worker keeps to `docs/sops/events-and-watches.md`.

## Change it

[`cases.json`](cases.json) holds prompts, what happens in the worker and the rules. [`grade.py`](grade.py) holds the
rules, [`parcels.py`](parcels.py) the worker, [`run.py`](run.py) the sessions. A new rule needs a transcript that
breaks it in [`tests/test_babysit_eval.py`](../../tests/test_babysit_eval.py):

```sh
cd kits/base && python -m pytest tests -q
```

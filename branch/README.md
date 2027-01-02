# branch

Try something on the live system without changing it, look at what it did, and then make it real or throw it away.

A call in a branch sees everything that is live. What only reads runs live. Before anything else runs, the branch gets a copy of the worker that
serves it, with a copy of its files, and the call goes there. Calls that those make, the jobs that they leave and the events that they cause stay in the
branch too. Any worker takes part, in any language, and none of them has to know of branches.

```bash
iii call branch::open name=tea note="end the sale of tea"
iii call branch::run branch=tea function=shop::discontinue payload='{"sku":"tea"}'
iii call branch::show branch=tea      # the calls, the changes, and what would go out, such as mails
iii call branch::merge branch=tea     # or branch::drop
```

| Function | What it does |
|---|---|
| `branch::open` | Opens a branch. Without `name` it gets one. |
| `branch::run` | Calls a function in the branch, and writes the call and its outcome down. |
| `branch::list` | The branches that there are. |
| `branch::show` | What a person looks at before they say yes: `calls`, `changes` (before and after), `held` (what would go out) and `refused` (what did not run, and why). |
| `branch::merge` | Makes it real, see below. |
| `branch::drop` | Throws it away, with its copies. |
| `branch::enter`, `branch::apply` | For the engine, and for the job of a merge. Nobody else calls them. |

## What a merge does

It does not copy files back. It makes the calls of the branch once more.

1. On a fresh copy of how things are now. When a call gives another answer there than in the branch, or something else would go out, nothing is changed, and
   the error `MOVED` says what is different.
2. On the live system, as one durable job. When something stops in between, the job goes on where it was, and none of its calls runs twice.

The live system can still move between the two. Then the branch is merged and its `trouble` says which call gave something else.

`NOT_ALL_RAN` refuses a merge when something that a call needed did not run in the branch, because then nobody has seen what it does. A branch can not merge itself.
`branch::merge` does not ask a person. With `approval-gate`, allow an agent `branch::open`, `branch::run`, `branch::show` and `branch::list` and nothing else of it:
then a merge waits for a person, who looks at `branch::show` first. `lang/bench/os/branch/agent.mjs` of iii-hq/iii does so with the harness.

## Settings

| Setting | |
|---|---|
| `hold` | Functions that reach the outside world, as `{ function: "mail::send", answer: null }`, or `mail::*` for all of a worker. In a branch they are written down and get `answer`. |
| `empty` | Workers whose copies start with nothing. `["queue"]`, because what it keeps is work on its way. |
| `never` | Workers that are never copied. |
| `closed` | Functions that `branch::run` does not call, such as `secrets::*`: what only reads runs live, so without this a branch would be a way around the rules for an agent. Workers inside a branch still call them. |

## What it needs, and what it can not do

- `state` and `queue`, and a project that Compose runs: it starts the copies, in `.iii/branches` of the project.
- The engine written in iii, which sends each call where it belongs (`engine/iii/src/branches.iii`). The engine in Rust does not know branches.
- A copy has what the worker keeps in files. What it keeps only in memory is not there.
- A worker that connects to something outside by itself, and not in `hold`, is not copied, and the call is refused.
- Changes of `state` are shown against what is live now, not against the time of the copy.

How it works underneath, and its tests: `lang/bench/os/branch/PROTOCOL.md` of iii-hq/iii.

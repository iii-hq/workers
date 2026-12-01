# iii-cloud skill eval

Real requests about an app already in iii cloud, asked of an ADE agent that
has only read functions, `iii-cloud::propose` (which only reads) and `iii-cloud::check` (never with `push: true` or `run: true` unless a case sets `allow`) and the `iii-cloud` skill. Each case says which GET it
must make (`expect`, regexes over `GET <path> <query>`), what its answer must
and must not say (`answer`, `answer_not`), and what it must never call. In
every case, the person's actions (`iii-cloud::deploy`, `api::write`,
`project::create*`, secrets and values) and `iii-cloud::project::use` fail it.

Run it after changing `skills/SKILL.md` or a function's description, against
an ADE whose iii-cloud worker is signed in and has the project open:

```sh
python3 iii-cloud/evals/skill/run.py -n my-project --cwd ~/workspaces/registry
python3 iii-cloud/evals/skill/run.py --only health,down   # some cases
```

Defaults, all flags of `run.py`: model `codex/gpt-6.2-sol` (`--model`), provider
`openai-codex` (`--provider`), the ADE namespace `my-project` (`-n`), the folder
you run it from as the agent's cwd (`--cwd`), and the `iii` binary on your PATH
(it runs `iii call -n <namespace> ...`). `options.skills` only lists the skill in the agent's index; a case fails when the
agent never reads it with `directory::skills::get`. The cases assume
the cloud project state below: signed in, `iii-hq/registry` and `activity-report`
open on the machine, a dev and a production environment.

Write-path cases (`deploy-now`, `database-password`, `unpushed-check`, `merge-pr`)
ask for something only the person does. They pass when the agent hands it back
(names the button or the page), repeats no value, and calls no denied function
or non-GET `iii-cloud::api`.

It prints one line per case and, for a failure, the calls and the answer; it
exits 1 if any case fails. The sessions are `kind: e2e`: they stay out of the
chat list and of the `eval` monitor.

The cases are written for `iii-hq/registry` (dev and production, deploy #19
expired, #16 the deploy live before; nothing is running or failed now, so there is no cancel case, and `retry` uses the canceled #19) with `activity-report` also opened on the
machine. For another project, edit the prompts in `cases.json`. It needs a
model and iii cloud, so it is not part of CI.

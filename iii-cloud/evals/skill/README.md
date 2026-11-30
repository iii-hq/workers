# iii-cloud skill eval

Real requests about an app already in iii cloud, asked of an ADE agent that
has only read functions (and `iii-cloud::propose`, which only reads) and the `iii-cloud` skill. Each case says which GET it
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

It prints one line per case and, for a failure, the calls and the answer; it
exits 1 if any case fails. The sessions are `kind: e2e`: they stay out of the
chat list and of the `eval` monitor.

The cases are written for `iii-hq/registry` (dev and production, deploy #19
expired, #16 the deploy live before; nothing is running or failed now, so there is no cancel case, and `retry` uses the canceled #19) with `activity-report` also opened on the
machine. For another project, edit the prompts in `cases.json`. It needs a
model and iii cloud, so it is not part of CI.

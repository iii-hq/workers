---
name: iii-cloud/onboarding
description: >-
  The eleven steps from "put this on iii cloud" to a deploy that is Ready, and
  who does each one.
---

# Onboarding a project to iii cloud

Plan first. Before you call anything, tell the person the steps, who does
each, and that you only need them for two browser moments: the device approval
and the GitHub authorization (and, for a repository with no compose file, to
merge its pull request and import the project). Then do each step and say when
you are done with it.

Keep the page open beside the chat:

```
ade::workspace::open {screen: "ext:iii-cloud"}
```

A chat message with the marker `iii-cloud hand-off <id8>` comes from the page. Call `iii-cloud::handoff::brief {handoff_id}`, read its `kind` (`ready`, `deploy_fix`, `import`, `pull_request` or `auto`), and continue at the step it names. When its `problem_ids` is not empty, fix only those problems and leave every other one as it is.

## 1. Connect

Call `iii-cloud::status`. When `connection.status` is `connected`, go on. (The ids for `iii-cloud::api` paths, `team_id` and `environment_id`, come from the brief, not from status.)

Otherwise call `iii-cloud::connect {method: "browser"}`. The answer has
`device.user_code`. Tell the person to type it at the cloud's device page. Never
build a link with the code in it. Then wait for the sign-in:

```
harness::observe {function_id: "iii-cloud::on-change",
  filters: {"input.kind": {"$eq": "connection"}, "input.terminal": {"$eq": true}},
  lifecycle: {expires_in_ms: 600000}}
```

When it expires, observe again.

With `BROWSER_SIGN_IN_UNAVAILABLE`, the cloud is too old for browser sign-in.
Offer an API key. The person saves it on the page. Then call
`iii-cloud::connect {method: "api_key", secret: "<the secret's name>"}`. The
worker finds the team and the environment from the key. A key cannot import a
project or change settings, so tell the person what it cannot do. With
`KEY_SIGN_IN_UNAVAILABLE` the cloud cannot find them from the key: use the browser,
or send `team_id` and `environment_id` with the key.

## 2. Resolve the project

Call `iii-cloud::project::resolve {path}` with the project's folder. Read
`cloud_project`, `environment` and `importable`.

- Found: go to step 3.
- Several teams and no match: `team` is null. Ask the person which team.
- Not imported, `github_access` false: ask the person to connect GitHub to
  the team in the iii cloud console. This is the GitHub authorization. Resolve
  again after. (`iii-cloud::api` only reads: you cannot start it.)
- Not imported, `importable.manifests` empty: look for a
  `worker-compose*.yaml` yourself first (`git fetch`, then `git ls-tree -r
  --name-only origin/<default branch>` and the folder). A `.yml` or a plural
  name is not detected: rename it to `worker-compose.yaml` in your branch. A
  `worker-compose.yaml` there means iii cloud could not read the repository:
  ask the person to check its GitHub access, and resolve again. None: the
  repository needs one before it can be imported. Write
  `worker-compose.yaml` from what it runs today (a `docker-compose.yml`, a
  `Procfile`, a `Dockerfile`, the `package.json` scripts, the README's run
  command), on a new branch from the default branch, in a worktree of the
  person's folder, never in their checkout (`git worktree add -b <branch>
  <dir> origin/<default branch>`). Step 3's worktree replaces it after the
  import: remove yours then (`git worktree remove <dir>`).
  - Read every service and its Dockerfile first. Then ask the person ONE
    `harness::ask`, each item with your recommendation: which process answers
    HTTP, whether it is public or team only, and its health path (step 6); and
    what iii cloud has no place for: a language outside the support matrix,
    system packages a Dockerfile installs, a volume, a second public port, a
    service other than Postgres (MySQL, Elasticsearch, and also Redis,
    RabbitMQ or S3 used by the app's own client: iii cloud gives `STATE_URL`,
    `QUEUE_URL` and `STORAGE_<ALIAS>_*` for the `state`, `queue` and `storage`
    workers, but the local run leaves them empty: code that connects to them
    at startup fails only here).
  - The process that answers HTTP: a `path://` container with the command it
    runs today in `scripts.run`, its runtime in `cloud.runtimes`, and its name
    in `cloud.web`. Neither iii cloud nor the local run waits for it to
    register with the engine. Give it `start_after` the other containers
    (`WORKERS_NOT_READY` says why).
  - Every other process of the project's own code (a job, a queue consumer,
    an internal API) must register with the engine: `iii compose` and iii
    cloud wait for each container to. Making it an iii worker with the SDK
    changes code the repository runs today; the other choice is to leave it
    out of iii cloud. That choice goes in the card. For a conversion, start
    ONE subagent for the app code, as the "Fix loop" of `iii-cloud` says.
  - A Postgres: the managed database, as "Databases" in `iii-cloud` says.
  - A credential the app reads (a password, a key, a token) becomes
    `${NAME}`, or stays `secret://NAME` where the app already resolves it
    through the `secrets` worker (iii cloud gives the value to that worker for
    the containers that name it). Never copy its value from the files it runs with today: the
    page asks the person for it. A setting that is not secret stays a
    literal or `${NAME:-default}`.

  A web app with a Postgres, for example (`access` and the health path are
  the person's answers):

  ```yaml
  containers:
    database:
      worker: package://database
      version: latest
    api:
      worker: path://./services/api
      start_after: [database]
      scripts:
        run: node src/index.js
      environment:
        DATABASE_URL: ${DATABASE_PRIMARY_URL}
        SESSION_SECRET: ${SESSION_SECRET}

  cloud:
    runtimes:
      api: node@24
    web:
      container: api
      port: 3000
      access: team
    healthcheck:
      path: /health
  ```

  Leave the files the repository runs with today as they are. Commit the
  files you wrote by name, push the branch and open a pull request to the
  default branch. The person merges it and imports the project on the page:
  wait as for the kind `import` in `iii-cloud` (the same filters, with an
  expiry), then resolve again. iii cloud's plan checks the
  file from step 4 on.
- Not imported, `importable` set: the person imports it on the page, choosing
  the environment name, whether it is production (production deploys by pull
  request; any other environment gets an assisted deploy), and one of the listed
  `manifests`. The page proposes `test`, not
  production. Observe `iii-cloud::on-change` with the filters
  `{"input.kind": {"$eq": "project"}, "input.record.cloud_project.id": {"$exists": true}}`
  and an expiry, then call `project::resolve` once: the project may be there
  already. The same when it fires or expires. Never import it yourself. When several were detected, recommend one with the cloud's
  `suggested_environment`. Each environment has one manifest; see "Several
  compose files" in `iii-cloud`.

## 3. Use a worktree

Call `iii-cloud::project::use {path, environment_id, mode: "worktree"}`.
Recommend the worktree. It holds commits only: when the checkout has
uncommitted changes, they stay in the person's folder until they commit them.
Unpushed commits do not come along. Tell the person.

Work in that directory from now on, by `cwd` and absolute paths, never in the
person's folder. When the project is in this chat's folder, the worktree is open
to the chat already, and the chat stays where it is. When the project is
somewhere else, offer the worktree before any call there, say in one sentence
that they press "Use for chat" on its card, and end your turn there:

```
ade::working-directory::propose {path: "<project.workspace.path>"}
```

A worktree from an earlier run is reused: it is reset when its commits were merged, and otherwise picks a new branch name.

## 4. Check, and fix

Call `iii-cloud::check`. Read `plan`, `here` and every problem.

- Ask first (see the profile): each blocking `person` problem and each warning
  that is not about a variable or secret (`LOCK_MISSING` excepted), in one sentence with your
  recommendation, in one card, before the first edit.
- When the environment's compose file also serves another deploy (a
  Dockerfile, a CI workflow, tests), recommend a separate compose file next to
  it for iii cloud, left out of the other deploy, and check it with
  `iii-cloud::check {manifest: "<that file>"}`, naming it in every check. Never change the
  environment's setting: the person's deploy switches it.
- Then fix each problem whose `owner` is `agent`. The fix is in `iii-cloud/plan-codes`.
- Work in groups, quick fixes first and app-code changes last, and call `check {}` after each commit. See the "Fix loop" of `iii-cloud`.
- Check again after each round. The cloud plan stops at its first blocking
  step, so more problems can show up.

## 5. Write the `cloud:` block

Put `web`, `build`, `release` and `healthcheck` in the production compose
file, so they are versioned with the code. The block needs, on this machine, the iii version iii cloud's engine runs or a newer one:
iii 0.26 refuses it. `LOCAL_ENGINE_VERSION` blocks when yours is too old.
Only iii cloud's plan checks the block's content.

## 6. The web part

Read `plan.web_candidates`. Explain each option in one sentence, recommend
one, and let the person choose. Write `cloud.web` and `cloud.healthcheck`, then
check again. Every `WEB_*` code is the person's answer, not yours. Also ask
if the environment is public or team only, and which path is the health path.

## 7. Secrets

A database URL is not a secret. Follow the "Databases" rule of `iii-cloud`: add the `database` worker and bind `DATABASE_URL: ${DATABASE_PRIMARY_URL}`. Never ask for it (`DATABASE_FROM_CLOUD`).

Values are the person's, set on the page (Secrets & variables, and its
"values need you" row). Do not ask for them or list them: say in one sentence that the page waits for values. A secret the person types goes to iii cloud and
to the local `.env` (not a name read only through the `secrets` worker: the run here takes that one from the person's own `secrets` worker); you only see `set`, `left_empty` or `failed`.

With an API key, `secret::provide` answers `NEEDS_BROWSER_SIGN_IN` and the state stays `waiting`: the person signs in with the browser on the page, or sets the value on iii cloud's website. `local: "skipped"` means nothing was written to the `.env`: `local_skipped` says why (git tracks it, the compose file does not read `${NAME}`, or `vault`: it is read only through the `secrets` worker); a multi-line value is stored in iii cloud and skips the `.env` too. Never ask for a value in chat, even when the person offers, and never repeat one.

## 8. The local run

Call `iii-cloud::check {run: true}`. It installs, builds, runs the release
command, starts the compose file with the cloud's engine, waits for every
worker and the routes, and calls the healthcheck. It waits for the run itself (up to 240 s). When the call returns with
`run.status: "running"`, observe that run, never `sleep`, with an expiry near `run_timeout_s`:

```
harness::observe {function_id: "iii-cloud::on-change",
  filters: {"input.kind": {"$eq": "run"}, "input.id": {"$eq": "<run id>"},
            "input.terminal": {"$eq": true}},
  lifecycle: {expires_in_ms: 900000}}
```

On a failed stage, read `run.error` and `run.log_tail`, and the code in `iii-cloud/plan-codes` ("Local run failures"). Fix in the worktree and run again. The run copy moves every engine, http and ade port to a free one, and never uses 3111, 3112, 3113 or 49134. One run per workspace: a run of the same environment and inputs attaches to the going one, and any other answers `RUN_BUSY` ("A local run of <env> is going since HH:MM: stop it, or wait for it to end."; the message's `Fix:` part names the run to wait on): wait for it, you cannot stop it.

## 9. Commit, push, and for production open the pull request

In a hand-off, one call does it: `iii-cloud::handoff::push` (step 5 of the "Fix loop" of `iii-cloud`). Without one:

```
git add <the files you changed> && git commit -m "<message>"
git push -u origin HEAD
gh pr create --base <environment branch> --head <fix branch> \
  --title "<title>" --body "<check.report>

Changes: <one line of what you changed>"
```

Run it from the worktree. The fix branch is `project.workspace.branch`.

An environment that is not production (`pushes_directly` in the brief) has no
pull request: it gets an assisted deploy. Push only your fix branch, check and
run, and stop there. The person's deploy on the page sends the checked commit to
the environment's own branch (its first one creates `iii-cloud/<env>`; the
default branch is never pushed). Never push a branch an environment deploys
from yourself.

A check is ready only when its base commit is in the branch's history, the worktree is clean, and the run's commit equals the check's commit. A run of uncommitted files has a commit ending in `+dirty`, and it does not count. Commit first, then check and run. Use the `report` of the ready check as the body. `gh` uses the person's
own GitHub login. Run `iii-cloud::status {refresh: true}` to see the pull request.

## 10. Hand over the deploy

Your job ends when `check {run: true}` passed on the commit. Tell the person
to review and deploy on the page: the "Merge and deploy…" button for production
(its dialog merges and deploys), the "Deploy" button for any other
environment (an assisted deploy). Only the person deploys, merges, confirms a
waiting deployment, rolls back, or writes variables and settings:
`iii-cloud::deploy` and `iii-cloud::api::write` are denied to you, and you
never do it another way (`gh pr merge`, raw HTTP), even when asked. (A ready
fix that the person asks you to put live, in a chat of theirs that is no
hand-off's, is another thing: the `iii-cloud` skill's Boundaries.) The merge
is pinned to what you checked: the merged tree must equal the checked commit's
tree, and its first parent must be the base. If the person merges on GitHub
instead, tell them to confirm the waiting deployment on the page ("Confirm
deploy"). When the page reports `MAIN_MOVED`, `PR_HEAD_CHANGED`,
`SOURCE_CHANGED`, `VALUES_CHANGED` or `PLAN_CHANGED`, the plan is old: check again. `PUSH_STILL_RUNNING` means the
plan changed but iii cloud could not cancel the merged commit's deployment:
watch it.

## 11. Watch the deployment

```
harness::observe {function_id: "iii-cloud::on-change",
  filters: {"input.kind": {"$eq": "deploy"}, "input.id": {"$eq": "<deploy id>"},
            "input.terminal": {"$eq": true}},
  lifecycle: {expires_in_ms: 1800000}}
```

When it expires, observe again. Use the id of the person's deployment (`status.deploys`). When iii-cloud's own confirmed
deployment replaces it, that is not the end. When a deployment iii-cloud did
not create replaces it (a push by someone else), the deployment ends with
`outcome: "replaced"` and `replaced_by: <id>`. iii-cloud follows the
successor: tell the person, and observe the new id.

`status: "ready"` is proof that it is live: iii cloud moves the address only after the workers are up and every
replica answered the health path, when the compose file has one. Say it is live, with the address, and what
answered. Leave `E/health` alone at that moment: iii cloud reads it every 15 s, and until the first reading of a new
environment it says `down` with no workers and a `checked_at` from before the deployment. That is "not read yet",
never "it may be down".

A `needs_action` event carries the id of the push's deployment, not yours, so
that filter never sees it. Observe it for the environment instead, without the id:

```
harness::observe {function_id: "iii-cloud::on-change",
  filters: {"input.kind": {"$eq": "deploy"}, "input.record.status": {"$eq": "needs_action"}},
  lifecycle: {expires_in_ms: 900000}}
```

When it fires, tell the person to confirm it on the page ("Confirm deploy").

On `ready`, tell the person the URL and what the local run did not cover. On a
failure, including `no_route`, read the stage, the code and the log lines in
the event. Fix in the worktree, run `check {run: true}`, and open a new pull
request. The previous release keeps serving. A rollback is the person's: it is
one click on the iii cloud page, which you can't take for them.

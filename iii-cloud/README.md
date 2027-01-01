# iii-cloud

Take any project to iii cloud from your harness. The worker signs in to iii
cloud, shows the cloud's plan for a commit, runs your app on this machine the
way the cloud runs it, and keeps secret values out of your agent's context.
When you are ready, it merges the pull request (production) or, for any other
environment, sends the checked commit to the environment's own branch (an
assisted deploy), and deploys, pinned to the plan you saw, and follows the deploy to Ready. Your agent knows the path through the
`cloud-ready` profile and the `iii-cloud` skill. The worker adds the
`iii cloud` page to the console. This is a worker of your harness, not the
`iii cloud` command-line tool: the two are separate.

## Install

Add the worker to your harness, not to the project you are taking to the cloud.

```bash
iii call compose::add worker=iii-cloud
```

`iii call compose::add` resolves the worker and its dependencies, writes exact
declarations to `worker-compose.yaml`, and reconciles the Compose project.

## Upgrade

Update the worker (`iii call compose::update worker=iii-cloud`) to take the
newest version; `compose::add` only declares a worker the compose file lacks.
What survives: your sign-in, your projects, the checks, the
hand-offs and the choices you made, because they live in the data directory
(`data_dir`, below) and the worker reads them on start. What does not: a local
run going at that moment (it fails with `WORKER_RESTARTED`). If the worker
cannot read some of its records after an upgrade, it sets them aside in a dated
`state.json.bad-*` file next to them and says so on the page, wherever it opens;
if it cannot set the file aside it leaves it as it is and saves nothing over
it. Nothing changes in iii cloud. The page shows the worker's version in its settings.

The worker needs these on the machine:

- `git`.
- The [GitHub CLI](https://cli.github.com), logged in with `gh auth login`.
  The worker uses it to read and merge your pull request with your own login.
- Docker, only when your app has a database resource. The run here starts a
  local Postgres in it. Without a database resource, no Docker is needed.
- The worker itself runs on engine 0.26 or newer (`iii.worker.yaml`). The run
  here needs the iii version iii cloud's engine runs: the worker reads it from
  iii cloud (`LOCAL_ENGINE_VERSION` says when yours differs), and 0.26 refuses
  the `cloud:` block. `iii --version` shows yours.

### What changes for you

- In the chat of a hand-off, the agent no longer has the queue, the topics and the schedules: what they
  call would run without saying that an agent asked. An agent fixing a project that uses a queue or a
  schedule can't try one from that chat with a call of its own. It can once you write in that chat from
  the console or the iii app: your message brings that screen's own list of what is closed. The code it
  gives to `code-runner` always has the queue and the topics. Other chats have them as before.
- A schedule can no longer deploy, promote, restart, go back or change values in iii cloud. It answers
  `PERSON_ONLY`, one of your own too: a schedule can't show who made it, and an agent can have one made
  with your name. Do it on the screen.

## Quickstart

Ask your agent: "Put this project on iii cloud." Pick the `Cloud ready` profile
if you want it from the start. It plans the steps and does them. You act at these
moments, and only on the page or at the cloud:

- the sign-in code, typed at the cloud's device page;
- GitHub access, when iii cloud cannot see the repository yet;
- Create, on the page, which adds the project and its first environment;
- the values (secrets and variables) your app needs, typed on the page;
- the decisions your agent brings you, such as a choice between two fixes;
- the deploy: "Deploy" for an environment that is not production;
- merging the pull request, for production.

To drive it yourself, use the functions in order. Name the namespace your
compose file declares (`namespace:`) with `-n <namespace>`: without it `iii call`
looks in `default`. The default timeout is 30 s, so the long calls carry
`--timeout-ms`:

```bash
# 1. Sign in. Type the code it returns at <cloud_url>/device.
iii call -n <namespace> iii-cloud::connect method=browser

# 2. Find the project and its environment from the folder's git remote.
iii call -n <namespace> iii-cloud::project::resolve path=/path/to/your/project

# 3. Select the environment and create a worktree to work in.
iii call -n <namespace> --timeout-ms 300000 iii-cloud::project::use \
  path=/path/to/your/project environment_id=<environment id> mode=worktree

# 4. Check: the cloud plan plus the fast checks here. Add run=true to run the app.
iii call -n <namespace> --timeout-ms 300000 iii-cloud::check run=true
```

A project iii cloud does not have yet is added on the page ("Add a project"):
step 2 finds nothing to select until then, so there is no environment id.

`check run=true` waits up to 240 s. When the run is still going then, the call
returns with `run.status: "running"`: follow it with `iii-cloud::check::get id=<check id>`
(or observe `iii-cloud::on-change`, below). If your client gave up first (the
CLI's timeout), the check is still kept: read it with `iii-cloud::check::get`,
never start the check again. `iii-cloud::check::cancel` stops
the local run going for the selected environment (`RUN_CANCELLED`; `NO_RUN`
when none is going).

The answer of `check` lists each problem with its file, line and who fixes it,
and a `ready` flag. Deploy needs only iii cloud's plan to accept the commit: the
local run and the checks here inform, iii cloud runs its own stages and keeps what
is live when a deployment fails them. For production, open the pull request
from your fix branch (`gh pr create --base <environment branch> --head <fix branch>`)
and press
"Merge and deploy" on the `iii cloud` page. Any other environment gets an assisted
deploy: press "Deploy <commit> to <env>". The local run reads the environment's
console config over the compose file, as a deployment does.

`manifest=<path>` checks another `worker-compose*.yaml` of the repository
instead of the environment's; iii cloud changes nothing. Deploying a ready
check of that file is what switches the environment to it: the deploy sets
the environment's compose file first, and puts the old one back if the deploy
fails before a deployment exists.

To sign in with an API key instead, save the key in the secrets vault from the
page, then pass only its name:

```bash
iii call -n <namespace> iii-cloud::connect method=api_key secret=<secret name>
```

The worker finds the key's team and environment through the cloud. Older
clouds cannot do that: pass `team_id` and `environment_id` too. A key can check
and deploy one environment. It cannot import a project or change settings.

`iii-cloud::disconnect` signs out: it stops a sign-in that is waiting and
forgets the stored credential. It never deletes the secret from the vault.

`iii-cloud::project::forget` removes a project from this machine. Only what
is in iii cloud stays, along with the person's own checkout. Its row on Home
goes, with the worker's records of its environments (choices, checks,
hand-offs, local runs) and the worktrees and `iii-cloud/` branches the worker
made. Without `confirm` it deletes nothing and lists what would go, including
work that is on no remote. A running agent and the local runs of the project
are stopped first. The project in use can be removed too, even when it is the
only one: nothing is selected afterwards, and Home starts over.

## After the first deploy

The `iii cloud` page keeps working on the project. Its places, from the sidebar:

- **Overview**: what is live and what to do next.
- **Check**: the check, then the deploy.
- **Deployments**: the history, and a rollback.
- **Logs**: the environment's logs, live.
- **Secrets & variables**: the values, set here and in iii cloud.
- **Settings in iii cloud**: the environment's settings, on iii cloud's website.

A push to the environment's branch deploys it in iii cloud, and the page shows
that deployment. The next change to the project is a new check, then a deploy.

A screen that shows an environment asks for it by its id, in every call; it doesn't have to be of the
project in use, and what is in use stays as it was. `iii-cloud::status` answers `can`, the functions
this version of the worker has for a screen.

| Function | Args | Does |
|---|---|---|
| `iii-cloud::logs::said` | `environment_id`, `from`, `to`, `worker?`, `level?`, `search?`, `deployment_id?`, `unasked?` | What the log said between two times, each sentence once: the lines that differ only in numbers, ids and names are one group, with its count, when it was said, and whether it is `new` since the version that serves, `more` than before, or `gone` (said before it and not since, which can be told only once the version has served for as long as passed between two of them before). The lines that iii cloud marks as a warning or an error are read first, all of them; then crashes that say no level (`TypeError: ...`, `panicked at`) are looked for and told as errors; then the other lines, up to 40,000 of the window and as many before the version. In a busier log the others are a sample from the whole window: `whole` says which kinds were read to the end, `total` is iii cloud's own count, and a bar or a comparison that a sample can't give is `null` or `unknown`. A name never seen before the version (a setting, a host) is in the group's `holes[].new`. An agent may call it: its `search` looks in the lines that are read here, as it gets them, and iii cloud never gets those words, because what it finds would tell a value one letter after another. `SEARCH_HIDDEN` when a `.env` can't be read. |
| `iii-cloud::logs::lines` | `environment_id`, `group`, `from`, `to`, the same filters, `cursor?` | The lines of one group, newest first, a page at a time. An agent may call it. |
| `iii-cloud::environments::options` | `{}` | `{ options: [{ value, label, detail }] }`: for the form of a widget, the one that needs a look (`any`), then the active environments of your projects, production first, then by project. `detail` is the team. At most 64, read again after a minute. Only `any` when iii cloud doesn't answer, and empty when nobody is signed in. An agent gets the environment of its own hand-off, and no other. |
| `iii-cloud::api` | `path`, `query?` | Reads any iii cloud route as you. What a resource holds (its rows, values, messages and files) and the link to download its export are refused with `PERSONS_DATA`, and the signature of a link in any answer is hidden. An agent reads an environment's variables and configuration without the secrets somebody saved as ordinary values (`postgres://ana:[redacted]@db/shop`), and `hidden` counts them. In the routes that give a log (`/logs`, a deployment's `/events` and `/diagnoses`) it reads each line as `logs::lines` tells it, `hidden` counts the lines that lost something, and every line is `[redacted]` when a `.env` of the project can't be read. Its `q` keeps the lines of the page that have those words as it reads them (`next_cursor` goes on, also from a page with none), and is refused with `PERSON_ONLY` in `/logs/histogram`, `/logs/facets` and the other log routes: iii cloud would look in what is hidden too. An agent may call it. `iii-cloud::api::write` is yours only: it changes, and with `GET` it gives that link. |
| `iii-cloud::version::changes` | `environment_id`, `from`, `to` (deployment ids), `unasked?` | The commits, files and compose settings that differ between two versions, from the git of the project's folder, else from GitHub through your `gh` (a file both versions changed since they parted has no count of lines then). `compose.unread` says why a compose file couldn't be compared. Nothing of the repository runs. An agent may call it. |
| `iii-cloud::version::file` | `environment_id`, `path`, `from`, `to` | One file in both versions, at most 200 KB of each. A file that is a secret by its name (`.env`, a key) is never opened, and a link is only named. In any other, each secret it can tell by its name, its place or its look is hidden in its line, and `hidden` counts them. `unhidden`, here, in `version::changes` and in the logs, says that a `.env` file of the project (`.env.local` and `.env.production` too) couldn't be read, so a value of it may be shown. An agent may call it. |
| `iii-cloud::handoff::changes` | `handoff_id`, `unasked?` | What an agent changed in its own copy, before it is a version: the commits, files and compose settings as in `version::changes`, from the commit it started from (`base`) to the last one of its branch (`commit`), and how many files it is still at (`uncommitted`). `NO_COPY` when its copy isn't on this machine. Your screens read those of your teams; an agent, only its own (`NOT_YOUR_HANDOFF`). |
| `iii-cloud::handoff::file` | `handoff_id`, `path` | One file of that copy, as the agent started with it and as it last committed it, hidden like `version::file`: also what only the copy's own `.env` tells is a secret. Read by whom `handoff::changes` is. An agent that runs commands can read the folder itself. |
| `iii-cloud::promote` | `from_environment_id`, `to_environment_id`, `commit?` | Opens the pull request from one environment's branch into another's with your `gh`. With `commit`, only up to that commit, on a branch made at it (`iii-cloud/promote-<commit>`); refuses with `NOT_IN_BRANCH`, `NOTHING_TO_PROMOTE`, `REPOSITORY_MISMATCH` (the folder's `origin` is another repository: nothing is pushed) or `BRANCH_MOVED` (somebody moved that branch, before or after the pull request was opened). It pushes only where git says that the folder's `origin` is this repository on GitHub. The repository's own `pre-push` hook doesn't run: it is a program of whoever writes to the repository, and it would have your way into GitHub. Yours only: a call for an agent, or from what calls for others, is `PERSON_ONLY`. |
| `iii-cloud::secret::generate` | `environment_id`, `name`, `bytes?`, `replace?` | Writes a random value (32 bytes as hex) straight to iii cloud and answers with the name. Refuses a name that has a value, its compose file's default too (`ALREADY_SET`), unless `replace` is true. The run here doesn't get the value: a request for a name that run still needs stays open for it. When iii cloud's answer is lost, a name that changed is `MAY_BE_SET`, and whoever waits for it still waits. Refuses a name whose value another service gives (`RESEND_API_KEY`, `CLIENT_SECRET`, `SENTRY_DSN`) and says where it comes from (`GIVEN_ELSEWHERE`). `unchecked` says when it couldn't tell whether a random value works for that name, or whether iii cloud sets it itself. Yours only: a call for an agent, or from what calls for others (a queue, a schedule, `code-runner`), is `PERSON_ONLY`. |
| `iii-cloud::secret::provide` | `environment_id?`, `name` or `request_id`, `value` | Writes the value you typed to iii cloud, in the environment you name. A run here of that environment gets it in its `.env`; with none, `local` is `skipped` (`no_run_here`) and your folder's own `.env` stays as it is; with no folder here it is `no_folder`. Yours only: a call for an agent, or from what calls for others, is `PERSON_ONLY`. |
| `iii-cloud::values` | `environment_id?`, `manifest?`, `from?`, `unasked?` | The names an environment reads and which are set. `unasked` is for a page that reads them as it opens: an env file that is a pipe stays closed then, and `unopened` names it. When the compose file isn't on this machine the names are iii cloud's (`names_from_cloud`). An agent reads a value without the secret in it, and `hidden` counts those. An agent may call it. |
| `iii-cloud::values::save`, `iii-cloud::values::skip` | `environment_id`, `items` or `names`, `skip` | Saves the values you chose, or skips names for now, in the environment you name. Yours only: a call for an agent, or from what calls for others, is `PERSON_ONLY`. |
| `iii-cloud::logs::follow`, `iii-cloud::stream::follow` | `environment_id`, `worker?` or `kind`, `deployment_id?` | The live lines of an environment, or the events of a deployment (`deployment`), of its machines (`machines`) or of the environment (`environment`). Yours only. |
| `iii-cloud::clone` | `repository`, `path`, `cloud_project_id?` | Clones a GitHub repository (`owner/name`) into a new folder under your home folder. Refuses a folder that has something in it or is a link, asks for no password, and stops after 10 minutes. With `cloud_project_id` the folder is also remembered as that project's, so an agent can work on it, and the project in use stays. The project must be one you can open (`NO_ACCESS`) and built from that repository (`REPOSITORY_MISMATCH`). Then a folder that already is that repository is taken as it is, and nothing in it changes (`already_there`). Yours only: a call for an agent, or from what calls for others, is `PERSON_ONLY`. |

### Limits

What the log, the versions and the files can't tell, so that nobody takes them for more than they are:

- **A busy log is not read to the end.** One call reads 40,000 lines of the window and 40,000 from before the version,
  for at most 8 seconds. Warnings, errors and crashes come first. The ordinary lines are then a sample from the whole
  window: their counts are "at least", and one that was said only a few times may not be there. More than 40,000
  warnings and errors are read from the newest back, and `capped.at` says how far.
- **iii cloud decides what is a warning or an error**, and only those are sure to be read (`whole.problems`). It
  understands a level that is a word: first in the line or after one more word (`ERROR no van`, `shop ERROR no van`),
  as `level=error`, or in JSON with a `level` or a `severity` that is a word. The others are ordinary lines to it: a
  number, as pino and bunyan write (`"level":50`), a word after a date and a time (Python, log4j2), `[error]` after
  them (nginx), `levelname`. Such a line is told with the level it writes itself when it is read, but in a busy log it
  may not be. Print the level as iii cloud understands it.
- **A crash that says no level is looked for by three words**: `Error`, `Exception` and `panic`. Each makes iii cloud
  go through the whole time, in the one store it has for everybody's logs. So: none where the log has about 30,000
  lines or fewer, which are read instead; at most two at once; in the time before the version only the words that found
  something since, and not more than twice through it; hardly any part of a log twice (the last 10 seconds, and what
  lies between two parts that are searched as one). What was found is kept in this worker's memory until it ends or you
  sign out, as it was written but for the values of the `.env` files. If iii cloud is slow or refuses, the searches
  stop for a minute, everything else is still told, and `capped` says that a crash may be missing.
- **It isn't looked for each time the log is opened.** What was written since the last time waits for a minute. It
  waits for 15 minutes when no worker left, no crash was found, fewer than 5 errors were written and the version that
  serves was live for 15 minutes the last time. A version that went live since then ends the wait. `crashes_until` says
  since when nothing was looked for.
- **`Killed`, `Segmentation fault`, `FATAL`, `Unhandled` and `Traceback` aren't looked for in a busy log.** They are
  found in the last 10 seconds of a worker that left, for the newest 10 that left in the time asked for and among iii
  cloud's newest 50 events, and on the pages that are read anyway. When iii cloud doesn't say which workers left, they
  are found on those pages alone. An exception with none of the three words in its name
  (`requests.exceptions.ReadTimeout`, `stripe.CardDeclined`) that doesn't end the worker may be missing from a busy
  log, and so may a crash written in another way (`terminate called after throwing`). `capped` says so, but not when
  only errors are asked for. A line that only begins as a crash does (`OnError: continue`) is told as one.
- **A line that comes late is told when it comes within 10 seconds.** iii cloud passes a line on in about a second and
  its own live log waits 3, so the last 10 seconds of what was searched are searched again. A crash that comes later
  than that to a time that was searched already is told only once this worker is started again or you sign out.
- **A crash that was said before the version and isn't any more** is told as `gone` only when its word was looked for
  before the version too. A failure that has a level is `gone` once the version has served for as long as passed between
  two of them before. Until then it isn't in the answer: that it is missing doesn't say that it is mended.
- **A panic says why on the next line, and Java writes `Caused by:` on a line of its own.** Those lines are read for
  20 failures on each side of the version, the newest of each kind first. Older panics of a kind are left out of the
  count. A Java failure whose cause may not have been read is `unknown`, never `same`. A cause with neither `Error`
  nor `Exception` in its name is seen only where its line was read.
- **A moment with more lines than a page (1,000) is not read to its end**: `capped` says so, and what is counted beside
  it may look like `more`.
- **A number from 400 to 599 beside `ERROR` is read as a status**, so an app whose ids are that small has more groups
  than it should.
- **iii cloud keeps the log for 7 days.** A version that went live before that can't be compared with what came before
  it. With an API key there is no `total`: iii cloud tells it only to a person. In a time that goes on, only what was
  written since the last count is counted: a line that came late is not in it.
- **What is hidden is what this machine knows, and what looks like a secret.** The values come from the `.env` files
  (`.env.local`, `.env.production`, `prod.env`, not `.env.example`) in the project's folder, in the folders right
  inside it (1,000 of them, in 2 seconds: `unhidden` says when there are more) and where the environment runs. A file
  deeper than that isn't read, and neither is a value that was only typed in iii cloud: such a value is hidden only when its name or its
  look tells. A value with an ordinary name and look (`COLOR=blue`) is shown, or it would hide that word everywhere.
- **A `.env` that is a pipe is read as any other, and never written to**: 1Password's local `.env` files are such pipes,
  and may ask you first. It is opened when you check, open the values or read a log here, or when an agent calls a
  function, once for each call and for at most 2 seconds (two that give nothing can take 4, and many up to 10); never
  for a page that only opens or reads again (your screens say so with `unasked`; from an agent it changes nothing.
  `unhidden` says then that it wasn't opened, and your screens show it: opening the log hides what is in it), for
  the status or for what the worker does by itself, unless somebody asked before since the worker started. What it gave
  is kept in memory only, until you sign out or remove a project: 10 seconds for a check, a minute for a log, an hour
  for what the worker does by itself. A value that changed in 1Password meanwhile is hidden from then on, and the one
  before it stays hidden until this worker starts again: from then on an agent can read the old one in the older lines
  of a log. Another program that reads the pipe in the same moment can take its text: then it counts as not read.
- **When a `.env` can't be read, an agent gets no words of the log**: not in a hand-off's brief and messages, in
  `logs::said` and `logs::lines`, in the lines of a deployment or in iii cloud's own log routes. The counts, the times
  and the ids stay, and `unhidden` says which file. Your screens show the words, with the same `unhidden`. The files of a
  version and of a copy are not the log: an agent reads them, and what is hidden there is what could be read.
- **In the log, each secret it can tell by a part of its name (`apiKeys.acme`), its place or its look is hidden where it
  is answered**: in a sentence, its values, its sample and its lines. A value that is a secret and new is told as a new
  one, hidden. The ids of orders and requests, hashes, trace ids, names of pods, keys of a cache, line numbers, how many
  tokens a model used, `token expired`, the name of a setting that is missing (`Missing required secret: S3_SECRET_KEY`)
  and that one is empty (`DB_PASSWORD= PORT=80`) stay readable. What an ordinary log loses is the id after `token`,
  `session` or `auth`, with a `=`, with a colon or in JSON (`session: 57ab99c2`), each value of a cookie, a quoted value
  under a name such as `password`, `secret` or `token`, a number of four digits or more under `pin` or `password`, the
  random part of an address with `hook` in it, what comes in an address after `sig=`, `signature=`, `token=`, `key=`,
  `code=`, `auth=`, `jwt=`, `hmac=`, `sign=` and names that end so (a signed link, `page_token=` and `zip_code=` too), a
  line of nothing but 60 to 76 signs of Base64, a value of 24 signs or
  more that nobody writes by hand under a name that isn't an id's (`req_…` and `msg_…` stay), and the smallest and the
  largest number of a place where one of them is hidden. Shown are: a password of letters only or in capitals with a `_`
  after a colon with no quotes (`password: natal`), one of several words, one with no name beside it, one under a name
  in another language, and a short token whose beginning it doesn't know.
- **Everything between the first and the last line of a private key is hidden**, however it is written: in one line, in
  strings that are joined, in a comment, or in the log line by line, each a record of its own with something before it.
  So a program that only names both lines (`-----BEGIN PRIVATE KEY-----` and `-----END PRIVATE KEY-----`) loses what is
  between them, up to 200 lines. Of a key with no last line, what looks like Base64 after its first one is hidden, but
  not one whose pieces are shorter than 24 signs and have no line breaks. Shown are: one in short pieces or in hex with
  neither line around it, a last line of less than 24 signs, and one that was logged line by line when neither its first
  nor its last line was read, as in the sample of a busy log or in the answer to a search.
- **An agent reads no part of such a key in iii cloud's own log and in a deployment's lines either**, wherever a page or
  the time it asks for cuts it. With neither the first nor the last line there, a line is taken for a key's when it has
  64, 70 or 76 signs of Base64, as those have, and is the first that a worker wrote there and comes once, or comes with
  others like it and the same words around them (its colour, a time and other numbers may change). So an agent can lose an
  id that looks like that. Shown are: a last line that comes with no other line of the key, a line of another length or
  with a second one in the same record, and one with something else before it that changes each time, as a span's id.
- **In a file, each secret it can tell in the same way is hidden, and no other**. Shown are: a password in the values
  of an SQL `INSERT` or as an argument of a call; in a document, one in a table, one of letters only and a short one;
  the words of a wallet; one under a name in another language (`senha`, `contraseña`); a short token whose beginning it
  doesn't know; a number under a secret's name in a program's code (`const PIN = 48391;`, which is hidden in `.env`,
  YAML, JSON, TOML and HCL); and what a value has on its second line when it goes on there after a `\` or a `+`.
- **People's names and addresses in the log are shown as they are.** They are what the app wrote.
- **An agent's search covers what is read here**, not the whole log: in a busy one `capped` says that a line with those
  words may be missing, and there is no `total`. Your own search is iii cloud's, and covers all of it.
- **The live lines are for your screens only.** `iii-cloud::on-log` and `iii-cloud::on-stream` refuse any other
  observer (`PERSON_ONLY`), also one that was there before this worker started, and one whose worker the engine can't
  tell. An engine from before iii 0.26 can't refuse one, and doesn't get these functions at all. A screen older than this
  version (a page that is still open, or an iii app that doesn't close its own function yet) can be observed in their
  place: such a screen gets its lines as an agent reads them, with the values of the `.env` files hidden. While one of
  those files can't be read it gets no words, and each event says why (`unhidden`). Of the other functions only
  `iii-cloud::on-change` can be observed, and it tells what an agent may read: the lines of a deployment and its release
  command with the same hidden in them as in the log. An agent still reads that command as it is where you wrote it: in
  the compose file, and in the environment's settings (`iii-cloud::api`).
- **A value is hidden in a log however JSON or an address writes its signs** (`\/`, `\u003d`, `%2F`, `%2f`, the `+` of a
  form), also when one is written over the other, as JSON in JSON. Shown is one written three times over, in Base64 or
  hex, as HTML has it (`&amp;`), or with the signs that a shell (`\=`), a `.properties` file (`\:`), a compose file (`$$`)
  or Python's bytes (`\xc3`) put in it.
- **What a repository says is read within limits.** A compose file isn't read when it has more than 4 MB (also once the
  parts it repeats are written out), 128 parts one inside the other, 300 containers, 2,000 variables or 300 env
  files, more lists than can be read for its size, or takes 2 seconds: the check (`COMPOSE_FILE_NOT_READ`), the values,
  a value that is saved and `compose.unread` say which. The settings of two versions are compared for at most 2
  seconds, and `cut` says that there are more. A setting with more than 20 defaults one inside the other
  (`${A:-${B:-...}}`) is told as hidden. In place of any file, a device is neither waited for nor read, and a pipe
  only when it is a `.env`.
- **Two projects may share a folder**, and so a `.env`. A value isn't written to one that another project's environment
  used later: it is saved in iii cloud and `local` is `skipped`. Whose it is goes by the compose file the other one has
  in iii cloud at that moment, and by the one its last check named: either of them is enough to leave the file alone.
- **A `.env` that is a link becomes a plain file when a value is written to it**: what the link leads to keeps the old
  value. So folders that share one `.env` have two from then on. In one that is a pipe nothing is written: the value is
  saved in iii cloud, and `local` is `skipped` and says why.
- **A promotion goes by what git and GitHub say at that moment.** An SSH name of your own settings that reads as
  GitHub's (`github-work`) is taken for it, as your own `git push` there takes it. When the folder fetches from a mirror
  that is behind, promoting again can fail until the mirror has what GitHub has. The head of a pull request can move
  after it was looked at: look at it on GitHub before you merge.
- **A generated value can replace one that somebody else sets in the same moment**: iii cloud's write takes no
  condition.
- **A program that an agent runs can still reach what is yours.** The agent's own call to deploy, promote, clone or make
  a secret is refused, and so is one from the code it gives to `code-runner`, from a queue, from a schedule and from an
  observer that one of those made. `iii call` in a shell is not. An agent can also put that shell in a queue
  (`shell::exec` through `engine::queue::enqueue`). When it does so with a call of its own and approvals are on, you are
  asked first, and the question names `shell::exec`. With approvals off nobody asks. And the code it gives to
  `code-runner` puts any function that worker doesn't refuse in a queue with approvals on or off, and nobody asks.
- **"Always allow" given to `engine::queue::enqueue` is given to every function.** An agent then queues any of them and
  nobody asks, also one it is asked about when it calls it itself (`shell::exec`). Say yes to it once at a time.

## Automatic mode

The page's "Do it for me" (on the check stage of an imported environment, once it
has a check) hands the agent the whole way: readiness, the local run, and the
deploy of an environment that is not production. The import stays the person's
click. `iii-cloud::handoff` takes `kind: "auto"` with a required `mode` (`test` or
`production`, the person's choice on the page) and refuses with `NOT_IMPORTED`,
`CHECK_FIRST` or `MODE_REQUIRED`. What the agent does in an environment are
functions that check everything from the hand-off id; `iii-cloud::deploy` and
`iii-cloud::values::save` stay the person's.

## Let agents deploy to an environment

In an environment's Settings, "Agents can deploy here" lets any agent on this machine deploy to it without asking you:
from any chat, in iii's own agent or in Claude Code, and with nobody at the screen. It is off until you turn it on,
stays on until you turn it off, and is not there in production.

- The agent checks a commit (`iii-cloud::check {run: true}`), then calls `iii-cloud::auto::deploy {check_id}`. It
  deploys exactly the commit that was found ready, one deployment at a time, and refuses with `AGENTS_NOT_ALLOWED`
  where you didn't turn it on.
- It is what your own deploy does. So it creates what the compose file asks for, such as a database, points the
  environment at its own branch the first time, and changes its compose file to the checked one.
- Only a screen turns it on (`iii-cloud::agents::allow`). The worker asks iii cloud each time whether the environment
  became production, and looks again right before each write, so turning it off stops a deploy that wasn't sent yet.
- What you told one agent goes first. One you stopped, or that you let only look, deploys nothing there from its chat,
  and no other agent deploys what it checked. Starting it again gives it back. An agent in another program, such as Claude Code,
  doesn't say which chat it is in, so there this holds only for what it checked as part of that work: to keep it out,
  turn this off.
- It is kept on this machine, not in iii cloud. Signing out or removing the project from this machine turns it off.
- It covers every program here that can call the worker, not only agents: a schedule, a queue or a script too.
- It gives nothing else: restarting, going back, values and secrets stay as they were.

A push to the branch an environment deploys from is a deployment, whoever makes it, with this on or off. An agent that
runs git pushes to `iii-cloud/dev` with your own login, and iii cloud can't tell that push from yours. If you don't want
that, keep the agent asking you before it runs `git push`.

## When something breaks while it runs

`iii-cloud::handoff` with `kind: "live_fix"`, an `environment_id` (any environment
you can open, not only the selected one) and a `moment` (from when to when, and
the version, group, worker, log line or request you point at) starts an agent on
it, in its own copy of the code and its own chat. The worker gathers what iii
cloud knows of that moment and marks what other people wrote (log lines, request
paths, commit messages) as data, never instructions. Without a folder of the
project on this machine it answers `NO_FOLDER`.

You say how far it goes, with `reach` when you start it or later with
`iii-cloud::handoff::reach`:

| Reach | The agent |
|---|---|
| `look` | Reads, and says what it would do. |
| `prepare` | Works in its copy, tries it here, and deploys what is not production. The default. |
| `production` | Also acts on production: at most 3 deployments, then it asks you. Going back is always open. |

You give more on a screen: this page, or iii cloud in the iii app. Less, and Stop,
work from anywhere.

**What is closed, and what is not.** What passes a call on for somebody else can't give
`production`: a queue, a schedule, an observer, a request from outside, `iii call`, an
agent's own call. Code that runs can. An agent that can run programs on this machine,
install a worker or put a script in the web page can give itself `production`, because
iii can't tell that code from your screen. It could already deploy. So keep an agent
that runs commands asking you before each one, and protect the production branch on
GitHub.

When a hand-off gets `production`, every open screen is told at
once, and this page says it over whatever you are looking at, with Stop: from which kind
of screen it was given and when, as far as the worker knows, and whether that was on the
device the hand-off was started on (`known_device`). A screen is known by a random text it
keeps on its device and sends as `device`; the worker keeps a hash of it and answers it to
nobody. When the start named no device, `new_connection` says whether that screen connected
after the hand-off began: it may well be your phone. It is in `status.production` and in
`iii-cloud::on-change` of kind `production`, for a day after it ends too. `given` in
`iii-cloud::handoffs` keeps it for good.

`production` takes two calls from one connection. The first changes nothing and answers
`confirm`; the second brings it back, within 60 seconds and once:

```
iii-cloud::handoff::reach { handoff_id, reach: "production" }           -> { reach: "prepare", confirm }
iii-cloud::handoff::reach { handoff_id, reach: "production", confirm }  -> { reach: "production" }
```

`iii-cloud::handoff` with `reach: "production"` starts at `prepare` and answers `confirm`
too, and so does `iii-cloud::handoff::bind` when it names another chat for a hand-off that
has `production`. A screen does one thing for all three: it sends `confirm` back with
`iii-cloud::handoff::reach`, after `bind` when it opens the chat itself.

An iii app for the computer from before 21 December 2026 does not say that it is a
screen: update it.

Before each write the worker reads everything
again: that the hand-off goes on and is not paused by a question, that its reach is
still what it takes, that the version serving is the one the agent saw
(`MOVED_ON`), and that a deployment is of the commit its newest check found ready.
Lowering the reach or stopping the agent ends what was not sent. What it did stays
in the hand-off (`acts`), with the version to go back to (`undo`), and
`iii-cloud::handoffs` lists every hand-off of every environment, with who handed it
over (`started_by`), when it went wrong (`moment`), what was answered to its question
(`answered`) and how many deployments it has left (`deploys`).

Once its change serves, the worker looks for the same problem (`verify`), and says what it saw. It
never says that the problem is gone: nobody can see that by watching.

| `verify.state` | It means |
|---|---|
| `verifying` | It is being looked for, for as long as it took to show: 5 to 30 minutes, and at least 25 when failed requests are all that showed it. |
| `not_seen` | It was looked for in all of the time from `seen.from` to `seen.to`, what was changed served there, and it was not there. |
| `came_back` | It was there again at `came_back_at`, or, while it is `verifying`, the worker it is about was not ready. `note` says which: “orders was not ready 12 minutes after the change.” |
| `not_known` | It could not be looked for. `note` says why. |

An agent is sent back only for the problem it was given. That is its line in the log, a restart of its
worker when that was the problem, or failed requests when those are all that showed it. Those have to
be more than the version before had by chance, counted since the look before. When nobody knows how many
that had, at least 10 since the change, and 9 in 10 of all that came. What fails beside it, and what
another worker does, is a doubt.

`seen` has the numbers, each only when it was read: the requests that iii cloud surely counted after
the change and how many failed (`requests`, with those from `before` the version that had the
problem), the messages of the queue that had failed (`queue`), and whether every line of the log was
read or only the problem's own words were looked for (`log.whole`). It also comes with `not_known`
when failed requests are all that showed the problem and some failed since: iii cloud doesn't say
which, so the numbers are all there is.

iii cloud reads its two ingresses every 5 minutes, and may have the count of one of them later. So
`requests` begins about 10 minutes after the change and ends one reading before the newest: a first
watch of 5 minutes has none, and the looks after it do.

`doubts` has what to weigh beside that, each a fact with its numbers, ready to show (`text`). What is told
is kept, and may be read a day later or a week. So every sentence, `note` too, is in the past and says when
it was so. What the first watch saw of another worker stays there for the later looks:

| `kind` | For example |
|---|---|
| `took_longer` | It took up to 38 minutes to show. |
| `rare` | Before, it could go 10 minutes without showing. It hadn't shown for 52 minutes before the change. |
| `still_failing` | 3 of 812 requests failed, the last about 2 hours after the change. Before the version that had the problem, 1 of 900 did. 3 messages waited for orders::label 34 minutes after the change. |
| `around` | 5 of 8 requests failed in the 15 minutes around the change. |
| `new_error` | mail had a new error in the first 34 minutes after the change, said 200 times: “orders::label not found”. An agent, and whoever listens to `iii-cloud::on-change`, gets it without the words of the log. |
| `restarted` | mail restarted 7 times in the first 34 minutes after the change. mail was not ready 34 minutes after the change. |
| `late_log` | 2 hours after the change, the newest line of orders in the log was 86 minutes old. 9 minutes after the change, the log had no line of orders newer than 30 seconds after it. |
| `replaced` | Not seen in 2 hours, until #59 took its place. |

It keeps looking: about 1, 2, 4, 8, 16, 24 and 26 hours after the change (`next_look_at`), until it was
watched for twice as long as the problem took to show and nothing says that it may only not have
shown yet (`rare`), and once more after that, for the lines that came late. What is told is of the first
24 hours. A later look does three things: whether what was changed still serves, whether the problem
is there, and the counts; and it says when the log stopped. It moves `seen.to` on, or finds the problem
again; one that can't be done leaves all as it was, with the requests that it counted.

The time ends (`replaced`) with the first version that went live after the change, or when the value it
set was saved again, whatever it is now. iii cloud says when a value was last saved and not when it was
first: then the time ends with the look before.

A problem that came with no failed request may be a schedule's. iii cloud doesn't say when a
schedule ran, so `seen` can't say whether it did since the change: the looks over the day are what
tells.

**Limits.** What it can miss, because iii cloud doesn't say it:

- Which request failed. It has the counts of 5xx answers, every 5 minutes, and no path.
- A failed request that iii cloud counts later than its next reading: it is told in the 5 minutes it was
  counted in, or not at all when both ingresses were missed twice in a row.
- A line that comes more than two hours after the time it says: each look reads the last two hours
  before the one before it again.
- A line of a machine whose clock is wrong. How often the problem was said before the change is
  counted, so a clock that is up to two hours behind shows. It doesn't when that can't be counted (the
  worker was off when the change went live, or the search failed). A clock that is ahead makes a late log
  look on time, and writes a time after another version took its place.
- A value that is saved again as it was in the first 30 seconds.
- The state of a queue when it was read: `queue.to` is the time of the look.
- A new error that iii cloud keeps as an ordinary line: `new_error` has only what it marks as an error.

And what it says, and doesn't:

- **Nobody came before the version.** When failed requests are all that showed the problem, and nobody used
  the app in the hour before that version, or the version is older than about 7 days, it says that the problem
  is back only when at least 9 in 10 requests fail, and 10 or more. When fewer do, it says `not_known` with
  the numbers, and the agent isn't sent back: read them. When something else fails that many, it says that the
  problem is back: iii cloud has no reason for a failed request. The note has the numbers.
- **Other words, same failures.** When the change only makes the error say something else, it is `not_seen`
  while as many requests fail. The failed requests are told beside it.
- **Another version by then.** It was there again at `came_back_at`. When that is found at a later look,
  another version may serve since, and the note doesn't say so.
- **The computer slept.** When this computer is off or asleep for about a day after the first watch, there are
  no more looks, and what is told is of the time until then.
- **A queue in another namespace.** A queue or schedule that runs in another namespace under a name of its own
  isn't recognised, and what it calls is let through.
- **Few requests.** With few requests, or when only some of them fail, it can take 16 hours to say that it is
  back, or it stays `not_known` with the numbers.
- **After it was watched long enough.** A problem that showed fast is watched for two hours. When it comes back
  after that, nobody is told.
- **The second look came late.** When it comes more than about an hour after the change, because this computer slept or
  the app was down, the numbers of the requests may stay as they were: `requests.to` says until when they are. The
  problem itself is still looked for.
- **Later looks tell three things.** A later look doesn't say that the worker isn't ready, is in a crash loop
  or has a new error.

A failed deployment's fix (`kind: "deploy_fix"`) starts its chat by itself with
`draft: false`, on the model of your newest chat. Without it the caller opens the chat,
as this page does.

When the agent is done, what it could do in production ends. It has it again when the
problem comes back while it still waits for that, within the same 3 deployments, or when you
give it again. One that comes back later is told to you, and starts no agent.

A hand-off acts on production only in a chat of iii's own agent. One in Claude Code, or in
another agent, does not say which chat a call is from, so there the agent prepares
everything and production stays yours. The page and the hand-off say so
(`reach_note`). A pull request into a branch with a merge queue is yours to merge too.

### What else to know

- An agent that drives the browser, or the screen, where this page is open can press the
  buttons on it.
- An agent that runs commands can also use your `gh` and your git to merge or push,
  without this worker. With `iii call` it can call what is yours here (`iii-cloud::deploy`,
  `iii-cloud::secret::generate`, `iii-cloud::values::save`).
- A worker that joins this iii to another one (`bridge`) calls there like any program and
  brings the answer back, so it reaches what is yours there (`iii-cloud::deploy` too). Keep
  `bridge.invoke` from your agents.

| Function | Args | Does |
|---|---|---|
| `iii-cloud::auto::deploy` | `handoff_id` or `check_id` | With `check_id`: deploys that ready check where you let agents deploy ([above](#let-agents-deploy-to-an-environment)), or refuses with `AGENTS_NOT_ALLOWED`. With `handoff_id`: deploys the hand-off's newest check when it is `ready`, only while the hand-off is going and, without the reach `production`, only while iii cloud says now that the environment is not production. With it: opens the pull request when there is none, waits for its checks (up to a minute for them to start, when the production branch has workflows), merges it with your `gh` and follows the deployment (`why` and `expected_serving` are required). A branch with a merge queue is yours: `ASK_THE_PERSON`. It does what the page's assisted deploy does, including pointing the environment at its own branch and at the checked compose file. Refuses with `NOT_AUTOMATIC`, `HANDOFF_ENDED`, `PRODUCTION_IS_THE_PERSONS`, `CLOUD_UNREADABLE`, `NOW_PRODUCTION`, `NOT_READY`, `NOT_YOUR_HANDOFF`, `MOVED_ON`, `PR_CHECKS` or `ASK_THE_PERSON`. Answers like `iii-cloud::deploy`. |
| `iii-cloud::auto::rollback` | `handoff_id`, `deployment_id`, `why`, `expected_serving` | Goes back to an older version that served. |
| `iii-cloud::auto::retry` | the same | Tries a failed deployment again; in production only of the commit its newest check found ready, or of its merge. |
| `iii-cloud::auto::cancel` | the same | Stops a deployment on its way. |
| `iii-cloud::auto::restart` | `handoff_id`, `group` or `engine: true`, `why`, `expected_serving` | Restarts a machine group or the engine. |
| `iii-cloud::auto::set` | `handoff_id`, `name`, `value`, `why`, `expected_serving` | Changes a variable. Never a secret or what reads like one, and never a name iii cloud owns. |
| `iii-cloud::auto::fill` | `handoff_id`, `items: [{name, how: "generate" \| "placeholder"}]` | Test mode only, non-production only. The worker makes the value (32 random bytes as hex, or `iii-placeholder-not-a-real-value`), writes it as a secret and answers names only. Refuses the whole call for a name the compose file does not read, `IIICLOUD_*` or `III_*`, a database URL, a name iii cloud binds, or one already set in iii cloud or in a `.env` file here (`ALREADY_SET`). It stops part way with `NOT_FILLED` (naming what it wrote) when the environment becomes production, a name becomes set, or a write fails. The values card marks such a name until the person saves their own. |

## Your account on a team's server

A team can keep its board or its chat on one iii that runs on a computer of iii cloud. With the
[`identity`](https://github.com/iii-hq/workers/tree/main/identity) worker there and here, and this worker on both, nobody needs an invite: each member
is known by their iii cloud account.

1. On the computer, set `provider: iii-cloud` in the settings of `identity`, and
   `identity::team::setup {name, url: "wss://<address>.iii.cloud/_iii/ws"}`. Nobody signs in to iii cloud there.
2. On your machine, sign in to iii cloud with the browser and open Team chat: it finds the team, and you press
   **Join**. On your next machine you are in as soon as you open it. `identity::join {url}` with the same address does
   it by hand, and so does the team link, one for everybody: Team chat and **Team…** in Kanban have it.

Whoever may open the computer gets in: share it with the team for that. Who can't open it (a Viewer, somebody of
another team) cannot come in by that address, not even with an invite: iii cloud itself turns them away there. An
invite needs an address of its own, the
[`invite_door`](https://github.com/iii-hq/workers/tree/main/identity#a-link-to-click) in the settings of `identity`.

- The other side gets a token made for that computer alone, which lasts ten minutes, and never your sign-in. It says
  your GitHub login (or your name), your name and picture, and whether you run the computer. Not your email.
- Whoever may open a computer also has its terminal. Who should reach only the board needs an invite, and that other
  address.
- To find a team, your machine asks each running computer that you may open whether it has one. Each gets such a token
  and learns who asked; nobody is put on a team by it.
- `identity-iii-cloud::token`, `identity-iii-cloud::verify` and `identity-iii-cloud::servers` answer the `identity` worker and nobody else. An API key
  is of an environment, not of a person, so with one connected here `identity::join` says `SIGN_IN_REQUIRED`.

## Configuration

The entry is `iii-cloud`. `config.yaml` only seeds the first start: after that
the live values are the ones in the console's configuration for the worker,
and a change there applies without a restart.

```yaml
cloud_url: https://cloud.iii.dev   # the console; calls go to its functions at <cloud_url>/_iii/ws (<cloud_url>/api/v1 while that socket is down). A change signs you out
iii_bin: iii                       # the iii the run here uses; it must be the version iii cloud's engine runs
gh_bin: gh                         # the GitHub CLI the check asks whether you are logged in (`gh auth status`)
merge_method: squash               # merge, squash or rebase: the gh pr merge flag
run_timeout_s: 900                 # the whole run here, from install to healthcheck
data_dir: data/iii-cloud           # records and run logs, relative to the compose directory
auto_fix: false                    # true: a check the person starts hands the agent every problem that is its to fix by itself. Off: the person picks one item or all on the page
```

## Event functions

| Function | Args | Called when | Event (what observers receive) |
|---|---|---|---|
| `iii-cloud::on-change` | none; filter on `input.kind`, `input.id`, `input.terminal` | After every change to a record | `{ "kind": "agent" \| "connection" \| "project" \| "check" \| "run" \| "secret" \| "deploy" \| "alerts" \| "handoff" \| "production", "id", "terminal", "summary", "record" }` |

`terminal` is true when a run or deploy finished, a secret was answered, or a
sign-in settled. A `project` event whose `record` is `null` says the project in
use was removed: nothing is selected. Notify an agent only on the end of something:

```bash
iii call harness::observe function_id=iii-cloud::on-change \
  filters='{"input.kind":{"$eq":"deploy"},"input.terminal":{"$eq":true}}'
```

It is the only function of this worker that anybody may observe (Limits, above).
The page observes it too, to stay live. Filter a deploy on its `input.id`. A deploy replaced by the worker's own confirmation is not the end, one replaced by someone else's deployment ends with `replaced_by`, and `needs_action` means the
cloud waits for a confirmation.

A failed call returns a code, such as `NOT_CONNECTED`, `CLOUD_ERROR`,
`WORKTREE_FAILED`, `IDEMPOTENCY_KEY_REUSED` or `DEPLOY_BUSY`. The message says
what to do. Some codes arrive in a record instead of a call's error:
`WORKER_RESTARTED` and `RUN_PANIC` on a run, `DEVICE_CODE_EXPIRED` and
`ACCOUNT_BLOCKED` on a connection. When `secret::provide` answers `local: "skipped"`, your `.env`
is tracked by git and the worker did not write it.

## What the run here does not cover

The run here repeats the cloud's steps in the cloud's order: the frozen install,
the build command, the release command, the compose file, every worker, the
routes and the healthcheck. It does not cover:

- The cloud's build container.
- Production's secret values.
- Its machine size.
- Real traffic.
- Queue, state and storage resources. They run with local defaults here.

The run here moves every engine, http and ade port to a free one. It never
uses 3111, 3112, 3113 or 49134, so your harness keeps running.

For these, the worker follows the deploy after the merge. When it fails, the
evidence goes back to your agent.

Secret values never enter your agent's context. You type them on the page. They
go to iii cloud and to the `.env` of the copy your agent works in (the page
shows that copy's path), and the agent only sees that they were saved.

A key your compose file reads through the `secrets` worker (`secret://NAME` or
`env://NAME` in a container's `config_override` or `environment:`; not the
connection of `database`, `storage`, `queue` or `state`, which iii cloud
replaces) is a value of the environment too: the page asks for it, marked "read
through the secrets worker", and iii cloud gives it to the environment's
`secrets` worker with the containers that name it as its readers. It never goes
to the `.env`. The run here works in your agent's copy, whose `secrets` worker
keeps a vault of its own there (empty unless values were stored in it), so a
container that resolves such a key at start fails in the run with the `secrets`
worker's `SECRET_NOT_FOUND` (`SECRET_FORBIDDEN` for an `env://` no grant lists);
your own vault is never copied into the run.

The skill and the profile ship in this worker: see the
[skill](https://github.com/iii-hq/workers/blob/main/iii-cloud/skills/SKILL.md)
and the
[`cloud-ready` profile](https://github.com/iii-hq/workers/blob/main/iii-cloud/agents/cloud-ready.md).

## The UI (for contributors)

The `iii cloud` page is built from `ui/`:

```bash
cd ui && pnpm typecheck && pnpm test && pnpm build
pnpm watch                      # rebuild on every save
```

`III_III_CLOUD_UI_WATCH=1` makes the ADE reload the page on a rebuild (hot
reload). `SKIP_UI_BUILD=1` makes `cargo build` use the existing `ui/dist/` instead of
building the UI, for Rust-only work. CI runs `pnpm test` and `pnpm lint` for `ui/`.

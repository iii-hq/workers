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
  here needs the iii version iii cloud's engine runs, or a newer one: the worker
  reads it from iii cloud, and `LOCAL_ENGINE_VERSION` says when yours differs. A
  newer one is only a warning, since iii cloud checks the project again with its
  own. With an older one there is no run here: `iii update` brings the latest.
  `iii --version` shows yours.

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
deploy: press "Deploy". The local run reads the environment's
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

Its `deploys` are of that environment alone. Of every project and environment it has the ones being sent
(`sending_deploys`), the ones still moving (`running_deploys`) and, once they ended, the ones that took a fix of
`iii-cloud::project::status` (`fix_deploys`): the conversation of a fix says how it ended, whatever the screen shows.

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

## A fix asked for from iii cloud

A hand-off with a `target` (the folder, the iii cloud project and the environment) works on that project and never
changes what the page shows. The control plane sends one when the person asks for a fix in iii cloud: `deploy_fix` for a
deployment that failed, that served and was rolled back, or that iii cloud holds because its plan has a problem the
code can solve; `live_fix` for an environment that is not well; `ready` for commits that never left the folder. It is
refused with `ALREADY_FIXED` when newer code is live or the environment is well again, and with `NOT_FAILED` when the
deployment only waits for the person's approval. The chat is filed under the machine's project the folder is of, whether
or not the target names it.

The log is text from outside, so the agent's first turn only reads (`investigate`, and `studying` in the page's status)
and answers with the cause, the plan and every risk it sees. With none, the worker sends the turn that fixes. With any
(the log gives orders, asks for a secret, or asks for something that deletes or exposes data), it stops and asks the
person, in one question that says them all: "Fix it anyway" or "Stop here". The fix ends at `ready`,
with its own check and, for production, its pull request: only the person deploys it. The worktree of a fix refuses a
`git push` to any branch an environment deploys. It is a guard against a mistake, not a wall: `--no-verify` passes it,
and the machine's approvals are what hold the agent's terminal. `iii-cloud::project::status` says how each fix goes
(`fixes`), and in `cause` whether the agent saw the cause or only took a guess at it: the first turn answers that, and a
later check corrects it (`cause_found`).

A failure that no change to the code settles is one of two things, and the brief, the message after a turn that changed
nothing and the answer of a sending with nothing in it say both. The cause is outside the code: the agent changes nothing
and says so in one line (`nothing_changed`, "The cause isn't in the code"). A value or a decision that only the person has
is missing: it asks for it (`harness::ask`), so the fix is `asking` and waits for them, never `nothing_changed`. A secret or
the value of a variable is never asked for there: the person sets those.

An agent that ends its turn while its check fails is sent on, three times at most. A question of its own that is open
(`harness::ask`) ends that: the fix is `asking`, and the agent hears nothing until the person answers. So each of those
messages says that what the agent left to the person stays theirs, and is asked. After the last one the fix is `failed`,
and `why` says how it ended: `needs_you` when the agent changed nothing for that message, which leaves the rest to the
person in whatever words it said so; `check_failed` when it tried and the check still fails; `stalled` only when it went
quiet, its last turn ended in an error or its chat takes no message. The reason is in its chat, and the page says so.

What the person asks of a check on the page (`kind: ready`, with no `target`) is among `fixes` too, from the first check
its agent gets ready on: `about: unpublished`, in any environment, so that it waits for them wherever they are.
It leaves when it goes live, when what it has is live in another commit (`stopped`, `why: already_live`), and when a newer
check of the person's is not ready (`failed`, `why: not_ready`). `not_live` of that environment says the commits that go and, once they are live, what stayed in
the folder: so it does for every environment that had a fix or a deployment from that folder.

One agent works on an environment at a time. A fix asked for while it works waits for it to end, and one asked for while
it waits for the person's answer waits for that too. Nothing is written in the chat that waits: it would read as the
answer. `iii-cloud::handoff` then answers `waits`, with `asks` while the answer is missing. There and in
`iii-cloud::project::status`, `waits_for` says for which agent it waits (`handoff_id`), its place in the queue
(`position`, from 1), whether that agent waits for the person (`asks`) and, when it asks about a risk, which
(`risk`): the fix's own `risk` stays null. The `state` is then `asking` for an ordinary question and `starting`
otherwise. `draft: true` says that the agent has not begun: its message is a draft in a chat, and the queue waits for the
person to send it (30 minutes at most). With no `waits_for`, it is its turn.

A `live_fix` about a moment (an `environment_id` and no `target`, see "When something breaks while it runs") is not in
that line. It goes beside these fixes, in a copy, on a branch and in a chat of its own: neither stops, joins, replaces or
waits for the other, and `iii-cloud::handoffs` lists both. A `deploy_fix` with no `target` that names an
`environment_id` answers the fix that is there for that deployment, at work or ready, and is refused with `AGENT_BUSY`
while a fix of another one is at work.

`deployment_number`, of each fix and in `waits_for`, is the number of the deployment as the person knows it, also of one
that is no longer among the last ones. It is absent when the fix is about no deployment, or iii cloud did not say it.

The fixes that wait are a queue of the environment, in the order they were asked for, however many. Asked for again, a fix
keeps its place. They begin by themselves, one after the other, when the agent that is there ends or is stopped. On its
turn a fix with nothing left to fix leaves without beginning, and `iii-cloud::project::status` says why for 14 days: a newer
deployment is live, or the environment is gone. One that can't begin yet keeps its place and is tried again: iii cloud
doesn't answer, or the machine is signed out or has no default model. `iii-cloud::handoff::stop` with the id of one takes
back that one only. The queue is kept with the worker's records, so another agent on the environment, or a restart, loses
and repeats nothing.

A fix that asked the person something, or ended with nothing to deploy, holds nobody. With `waiting: true`, the same
`iii-cloud::handoff::stop` gives it up, as it does one of the queue; one whose agent is at work is refused with
`NOT_WAITING`. Its branch, its copy, its pull request and its chat stay as they are. Asked for again, it is given up in the
same way and another fix begins, with an id and, when it left something, a branch of its own. One that only asks ends by
itself when a later deployment of the environment is live: `stopped`, `why: live_again`.

Each change of a queue, whoever makes it, is an `iii-cloud::on-change` of kind `queue`: the `id` is the environment's and
the record says which fixes wait there (`waiting`, the next one first). With the ones of kind `agent`, a page has all it
needs to know when to read `fixes` again, and reads nothing from time to time.

A fix that is ready does not hold the queue, and the next one does not take its place. The next one goes on from its
commit, in the same worktree and chat, on a branch of its own (`…-2`), so the ready one keeps its branch, its pull request
and the commit that was checked, and `iii-cloud::deploy` with its `handoff_id` and `check_id` puts up exactly that. The pull
request of the next one shows the commits of both and says `Includes #41.`. In `iii-cloud::project::status`:

- `fixes` has every one with what it takes (`commits`, `leaves_out`), whatever `folders` are asked about;
- while the next one works, fails or is stopped, the ready one stays `ready`;
- when the next one is ready over it, that one has `carries` (the ids that go up with it), and the earlier one is
  `stopped`, `why: replaced`, with `goes_with`. Works again, stopped or failed, it gives the earlier one its `ready` back;
- `asked_in` has the sessions of the other conversations where the person asked for it ("Publish my commits" begins a work
  in a conversation of its own), so each of them can show where it stands. It is absent when there is none;
- when the person puts the earlier one up first, the next one goes on over the new head of the environment's branch. A
  squash leaves other commits there with the same files: the worker writes the merge commit that says so, which changes no
  file, when the fix is sent or checked. A fix that was checked before that is checked again before it is `ready`;
- when the next one ends with nothing changed after the ready one, that one fixes its failure too: it is `failed`,
  `why: already_fixed`, with `fixed_by {handoff_id, about}`. It gets no pull request, and the deploy of the ready one says
  that it fixes both deployments. With no ready one before it, or when its agent said that it did not see the cause, it is
  `why: nothing_changed`.

The ready one allows no call without an OK any more; the one at work allows its own, as any fix does.

The pull request of a fix that went up with another one has nothing left to merge, and so has the one of a fix that took
back what it had, when the ready fix before it is up. Once a deployment of that merge is
`ready`, the worker says so in a comment there and closes it, with your `gh`. It closes only one that it opened itself, that
is still open and whose head is the commit that went up. The branch stays, and one that you open again is not closed again.
When GitHub refuses, the deploy is as it was and nobody is told: the worker tries again, less and less often, for 14 days.
A merge that somebody makes on GitHub after the agent ended its turn is not noticed here, and closes nothing.

A fix is over once its commit is on the environment's branch, whoever merged it and however: what that commit lacks from
then on is asked of nobody, and another press on the same thing is another fix. What the person asks for in its chat after
that is work again, from the moment its worktree has changes for it.

The records say it. The agent and the check it deployed have `went_up`, so neither is a next step on the page, and the
deployment has `fixes`, the ids of the failed ones it has the fix of. The fix has `deployed`, the id of that deployment. After a merge made on GitHub only the agent has it:
which deployment came of it is not guessed, and one may still have to be made.

It is the same on the page. "Fix with your agent" on a deployment, or on what is live, goes into the queue, and so do
words in the page's chat that say to fix a deployment that failed, which go with their fix, and `deploy_fix` with no
`target`, which is of the project in use. The check's hand-offs, "Do it for me" and the pull request work on the
environment itself and are in no queue. They leave a fix that is there in its place:

- one that is ready stays `ready`, and they go on from its commit on a branch of their own: its pull request can only be
  merged while its head is the commit that was checked, and one more commit there would take its deploy away;
- one at work gets the request in its chat;
- one that waits for the person's answer is what they are sent to (`asks`), and nothing begins;
- one that is ready and still ends its turn answers `AGENT_BUSY`: the branch can't change under an agent that works.

A question about a ready fix changes nothing, so the fix is `ready` while the agent answers it and after.

**"Fix #9 too"**, written in the chat of the fix of #8, is the fix of #9: it begins in its turn, and its sending asks for
one OK, as for any fix asked for in words. It is the same wherever the person writes: on this worker's page, in the whole
chat of the console or in iii cloud. Off the page the message goes to the harness and not by this worker,
which hears it before each step of the chat (`iii-cloud::on-pre-generate`, an observer of
`harness::hook::on-pre-generate` for the chats of fixes alone, which waits 3 s at most) and tells the agent that the fix is
taken and waits in line. Only what the person typed counts: not an option they picked, nor what a worker sent. A turn with nothing else in
it is not of the fix of the chat: one that was `ready` stays so, and nothing is asked of its agent. Words that name no
failed deployment, more than one, or this chat's own are the agent's, and so is a question. An agent that the harness runs
in another program (Claude Code, for one) has no such step, and gets the words as they are.

**"Fix deploy #9 of the shop"**, in any other conversation of the person's ("Ask this machine", the Console's, iii cloud's),
begins the same fix as the button does: with its own agent, in its own copy, in its own line, and on the page and
in iii cloud. The words have to say which one without doubt: the number, and the project by its name, by the card the
chat is about, or because this machine is linked to one alone. What this machine does not know as failed is read from iii
cloud first. In doubt nothing begins, and the agent asks which one it is; it never goes for the code in the person's folder.
The harness asks this worker (`iii-cloud::on-first-step`) only before the first step of a turn, and only in a conversation
with a message that begins by asking for a fix, to put one live or to publish commits, or with the note of what of the
person's work it is about. A conversation in which this worker spoke of a project is asked about at every step from then
on, as the chat of a fix is. No other one is read, or waits for this worker. A side chat is not one of the
person's here: see "Only in a conversation the person opened", below.

**"Publish my commits"**, or "Publique os meus commits do site-loja", in any conversation of the person's, begins the
same work as "Publish with your agent": their commits that are not live, in a copy of their own, to a pull request of
production. It ends in "Ready to deploy" and puts nothing live: "Deploy" does, and merges the pull request too. Its
sending asks for one OK, by the name of the commit.

- Any other words ("put what I did in the shop live", "Sim" to the agent's offer) begin nothing by themselves: the agent
  asks for the same work with `iii-cloud::publish { project? }`, and gets the same answers. Only the agent of a
  conversation the person opened may, in a turn that goes by their words, as the harness marks it: a channel, a
  schedule, a webhook, a side chat, a sub-agent, a pipe, a queue or an agent's code gets `PERSON_ONLY`, with where it is
  done. On a machine with a linked project every conversation knows of the function from its first word: the way is in
  its prompt (`inject_prompt` of an observer of `harness::hook::on-pre-generate`), whatever the person writes, so the
  harness calls nobody for it and waits for nothing. The chats of the works are left out, as their brief says how they
  send, and so are sub-agents. The agent never offers a `git push` in its place, and does one only when the person asks
  for that very push.
- Which project: the one the words name, by iii cloud's name or this machine's; else the one of the card, or of the
  conversation (as the one chosen in "Send work"); else the only one that is linked. In doubt nothing begins, and the
  agent asks which, naming the ones that have commits to go. The name alone is an answer. It asks for no folder, remote
  or branch. iii cloud's conversation is told only of the projects that are shared with it.
- What is not live is what the screens say (`iii-cloud::project::status`: `not_live`, `fixes`), so what went live in a
  squash is not published again. With nothing to publish, or with a work that has the commits already, nothing
  begins and the person hears what is live, or what waits for their press and what it leaves out. A work that is ready goes
  by its button or by words written there, and they hear which: "Deploy it", or with the project's name when more than
  one work is ready ("Deploy Shop"). They are read first as the person's would be, and said only when they put that very
  work live.
- In the chat of a fix, or of a work that is live, the work begins once that turn is over, and what was ready stays so.
- In the chat of such a work that is not live yet, they ask it to take the commits that came after it began too, in the same
  pull request. Any other words of the person's that ask for that do the same: `leaves_out` of the brief says which are left
  out, `next_step` and the note below say how they go (`git cherry-pick` in the work's own copy and the usual sending, one
  OK, and nothing read in the person's folder), and only when they ask. One that conflicts is settled, or left out by name,
  and what was ready stays. With none left out, the words are the press of its button, as "Deploy the fix" is.
- The agent is told that this work takes the commits, so that it pushes nothing by itself. It is guidance, and no lock.
- A question ("Do I have commits to publish?") begins nothing. `iii-cloud::project::status` has the answer, and the
  briefing of the control plane gives it to the agent of the person's conversation: how many, their names and, unless
  GitHub has them all, what to call when they ask to publish them. "Deploy the fix" is still the press of a fix's button,
  and the commits of a project that iii cloud does not have are its agent's to send.

**Which commits are not live** is told to the agent without being asked, when the person writes: it answered "nothing is
pending" from memory, with a new commit in their folder. It hears it only of the projects that its conversation dealt with,
because it has a work there or this worker spoke of the project in it: how many, up to three names, and what to call when
they ask to publish them. It is said once for each change, back to none too (`talks` in the state keeps the commits it
knows, of the 50 newest conversations besides the fixes'). It is the same reading as the screens' and as the one that
"Publish my commits" goes by.
What the conversation's own works take is said by where they stand. The agent of a work that takes the person's commits is
told which it leaves out, by name and commit, and how they go when they ask. Nobody else hears a name: no channel, schedule, side chat or sub-agent, and in iii cloud only
of what is shared with the conversation. What can't be read before the step goes on is not said, and is still news later.

**"Deploy the fix"**, in any other conversation of the person's, is the press of that button. The control plane
is who takes it, from the agent of that conversation (`control-plane::attention::respond`, its README, "Attention"). This
worker hears the words the same way and tells the agent which fix they mean, by its number and by the project's name as
the screens show it, so that it asks nothing: one is ready, and it is that one. The answer to the press comes when the
deploy has only begun, so the agent says that the fix is going live and where that shows, never that it is live. With
more than one the agent asks which, by name; with none it says so, and what there is: the fixes being made, and up to
three deployments that failed and have no fix yet, with the words that begin one ("fix #13 of loja-api"). Nothing begins
by itself. iii cloud's conversation is told how a fix begins and not what failed, because this worker does not know
which projects are shared with it.

**"Deploy the fix", in the chat of that very fix**, is the press of its button too, with no card and no question. There this
worker makes it, and not the agent, which has no such power whoever opened the chat: it hears the words before the agent
does (`iii-cloud::on-pre-generate`), presses with `control-plane::attention::put_live`, which nobody else may call, and
tells the agent to say that the fix is going live. The chat's strip shows how it goes.

- Only what the person typed counts, in the Console, the app, a terminal or iii cloud: the harness says so
  (`by_person` of the hook), and an older harness, which does not, puts nothing live. A log, a file, a report, a message of
  another agent, of a worker or of a channel, a schedule and the agent's own words are never it.
- Only the order counts: "Deploy the fix", "Put it live", "Publique o conserto", with a "please", the number, the project, the
  environment or "when it is ready". A question, or one word more ("Deploy failed again"), puts nothing live, and a fix that
  is ready is said to go by the button or by only those words.
- Only this fix goes, at the commit that was checked and ready when they wrote: what is sent after that waits for its own
  check and its own press. Words that name another fix, project or environment put nothing live, and the person hears which
  one this chat is of and where the other goes.
- Before it is ready nothing goes, then or later: "fix it and put it live when it is ready" is the fix alone. They hear what
  is missing, and say it again, or press, when it is ready.

It is the same for "Publish commits" and "Prepare the deploy" when their button is "Deploy".

**Where its work stands** is told to the agent of that chat too, when the person writes there: it went live, or failed, after
the agent's last words, and nobody else says so to it. One line for each work of the chat, with the state that the strip
shows: ready, on its way (in which deployment), waiting for an OK, live in which deployment, failed and where, or live
already by another way. It is said once for each change (`stands` in the state keeps what the agent knows; the answer to its
own sending counts), and only when they write. Of the works that are over in that chat, only the ones that are live are said.
Two that take the person's commits are told apart by the names of the commits.

The agent of the conversation where the person asked for the work hears the same, once for each change ("Publish my commits",
"Fix #N", "Deploy the fix" and the works that it was told of there; `works` of `talks` in the state): it had only the
beginning, and said "not live yet" long after it was. It hears also what the work's own agent knows by itself: that it waits
for the person's answer, in its own chat, that it ended with nothing ready, that it could not begin, or that it is over. In
iii cloud, only of what is shared with the conversation. That, and the commits that are not live, come as one text, and the
commits that such a work takes are not said a second time.
An agent in another program has no such step: `iii-cloud::status` has the deployments, and its brief does not say it.

Whatever this worker tells an agent of the person's words says in which language to answer them: the one the harness
named for the conversation and, when their words were too few for it to name one, the one of what they typed, which it quotes
on one short line.

**Only in a conversation the person opened**, all of the above: in the Console, the iii app, a terminal or iii cloud. In
one that a channel (Slack, Telegram, e-mail), a schedule, a webhook, another worker or an agent opened, the words may be
anybody's, and the agent of a fix edits and runs code with no OK. There nothing begins, whoever writes, nor in a side chat,
and the conversation goes on as any other. The agent of one that asks for the fix of a deployment, to put one live or to
publish commits is told to answer with where that is done (iii cloud, the machine that has the project or a new chat of the
person's), and not to do it: with nothing said, one pushed the commits to production by itself. It hears nothing of what this
machine has. In a channel the words have to say that they are of a deployment or of a fix; elsewhere the number of a
deployment that failed here, or a fix that waits, says it too. It goes by where the harness keeps that the conversation
came from (`iii.started_from`), never by what it says; one with no origin, or that can't be read, begins nothing.

The agent works on `iii-cloud/ready-<environment>-<part>`. The part is five characters that this machine drew once and
keeps: two people who fix the same environment get two branches and two pull requests, and the name says nothing of who
or where. Only this machine's own branches are resumed. A `ready-<environment>` of an earlier version is resumed when
its worktree or its local branch is here, and takes the new name unless GitHub has unfinished work of it, which its pull
request follows. One that is only on GitHub may be a colleague's, and is left alone.

A new fix never works on the branch of one that is over (live, stopped, failed, or with its pull request closed) while
GitHub has something there that the environment's branch does not: it begins from what the environment deploys, on the next
free number (`…-2`, `…-3`). What was sent stays where it is, whoever made it, so nothing is replaced by force, nobody is asked
whose commits those are, and a repository that forbids rewriting a branch is no different. Its first push makes its own pull
request. What the earlier agent left without a commit stays in the worktree. A pull request that is still open is not closed,
but for one whose fix went up with another (above).

## The agent reads its own request

Where the approval gate asks for an OK on every call, the agent of a hand-off reads what it was asked to do
(`iii-cloud::handoff::brief`) without one. The worker records it as the gate's own "always", of that one function in
that one chat, because the person who asked for the work asked for it to be read. The machine's rules still decide: where
they refuse the function, nothing is recorded. Every other call goes on asking.

## What a fix does without asking

One press of "Fix with your agent" or "Do it for me" on this machine, or of "Fix on <machine>" in iii cloud, is the OK for
everything up to an open pull request. An environment that is not production gets none: there the fix ends on its own
branch, checked, and you deploy it on the page ("Do it for me" deploys it, as its button says). Two kinds of call then go on without asking:

- creating, changing, moving and deleting files of the fix's own copy of the code (`coder::create-file`,
  `coder::update-file`, `coder::move`, `coder::delete-file`);
- `iii-cloud::handoff::push` of that fix, which in production opens its pull request too.

Each of these calls is in the activity's history as done by the fix, not as approved by the person. So is every change
of files, or sending, that a rule or a mode of the person's approval gate let the fix make: nobody was asked. Beside the button of
this machine the person reads what the press allows there. An environment whose kind is not known counts as production.

A fix handed to a chat of Claude Code changes the files of its copy the same way; what it sends from its terminal asks.
The other agents ask for everything: what they ask does not say, in a way this worker can check, which file changes.

The approval gate asks this worker about such a call only when nothing else decided it: `never`, `always_ask`, a rule, a
policy and what the person already chose come first. `iii-cloud::handoff::allows` answers from the record of the fix, not
from what the call says of itself. No answer, or one it is not sure of, means the call asks. A sending whose arguments
`iii-cloud::handoff::push` can't read asks nobody, `always_ask` or not: it would do nothing, so it goes back to the agent
with what is wrong and how to write it. So does a sending that would be refused before anything is sent (a file that is
not named, a secret, the wrong chat, a branch an environment deploys): the refusals of the list below are looked at before
you are asked, and again when the call runs. So does a sending of a fix with nothing new to send: it has nothing the
environment or the ready fix it began over does not have, or all of it is on GitHub, checked, with its pull request.
These always ask:

- a command in the terminal, and any other function;
- a file outside the copy, with every link followed; anything of `.git`; a whole folder; a file with a second name on the
  disk; a file that is there to hold keys (`.env`, `*.pem`, `id_rsa`, `*.tfstate`, …); and the settings of a coding
  agent (`.claude`, `.codex`, `.mcp.json`, …), where it could allow itself more;
- another chat. A sub-agent the fix started may change the files, when the harness says that this chat started it. It
  never sends;
- a fix that only reads now (its first turn, a risk not answered, a question), or one the person paused;
- a fix that ended, was stopped or was replaced, and the same chat used later for something else. Pressing the button
  again begins again;
- sending, once the person said no to a sending or to its pull request, or when somebody nobody can name wrote in the
  chat since the press: a message with no key of its own, which no client of the person's sends. What the harness writes
  there by itself (its skills changed, an event) is told by its origin, never by its text;
- "Do it for me" that no press of the page began. A problem of the check that the person hands over while it works goes to
  it, and the button says so: outside production it deploys;
- a fix nobody pressed for (the page starts one by itself after a failed check, or an agent asked for it).

**What the person writes to the agent** changes nothing of it: a message in the chat, an answer in their own words, words
of theirs in the order. While the agent works, the fix goes on as it did; and what they ask of one that was ready begins
again as the press did, until it is ready again. Nothing of it goes live without their Deploy.

**"Ask to check it again"** is such a press too. The deploy of a ready fix was refused for something its agent can put
right, as when the branch moved on, and the person asks for that in Needs you or in iii cloud. The worker writes the
message, once for each check however many times it is pressed (`iii-cloud::handoff::check_again`), and that fix goes on
without asking until the new check is made. Any other fix of the same chat stays as it was. Only the control plane of
this machine calls the function, for a press on a page of the console or from the person's own browser in iii cloud. On a
call that comes of a turn it is refused, so no agent renews what it may do. A press in iii cloud lasts while the person
lets their browsers act on this machine; if iii cloud also gave the work, its order has to stand as well.

What this worker writes in the chat by itself is not the person's word, to any fix there: it keeps the key and the hash
of each message as it goes. What the person writes on the page goes by a key of the worker's too and is not kept, and
one that they add to while it waits in the queue is not what was kept: both are theirs.

A fix that was ready stays ready when the worker starts again. Nothing is asked of its agent, also when the branch moved
on meanwhile: the press says so and offers to check it again.

**Who pressed** is read from who makes the call that opens the fix, as the engine names them, and kept with it:

- here, a page of this machine's console, in nobody's chat, that says the button was pressed;
- in iii cloud, the control plane of this machine itself, handing over an order it took. The mark "started from iii
  cloud" alone proves nothing: every call of the chat an order began carries it, so an agent that asks for a fix there
  on its own would show it too.

Anything else is a fix of unknown origin, and asks for every call.

**An order of iii cloud** goes on only while the person allows it. Before each of its calls the worker asks the control
plane (`control-plane::remote::order`) whether this machine took that order and whether iii cloud may still give agents
work in that project: sharing, "Accept work", its kind and the project, as they are now. Once one of them is off, or the
machine is removed there or signed out, the fix asks for every call from there on, also after it is turned on again,
until the person presses again. While the control plane does not answer, it asks. Also for an order:

- commits that never left the person's folder (`ready`) are not what that button fixes, so everything asks.

**What sending runs.** What the agent wrote runs before the person reads it, in two places:

- **On this machine**, as your user and outside any container. The commit and the push run the repository's git hooks.
  Then, when nothing blocks the fix, the run here installs the dependencies with their install scripts, builds the app
  and starts it. All of it can read and change what you can.
- **In your CI.** The push starts the workflows the repository has for one, with the secrets it gives them. GitHub takes
  the workflows from the branch, so one the fix changed runs as the fix has it.

A fix that changes a workflow, a git hook or an install script is sent the same way, without asking.

**To be asked before each sending again**, add `iii-cloud::handoff::push` to `always_ask` in this machine's
`approval-gate` configuration. The console's form has no field for it yet: read the entry with `configuration::get` and
`raw: true`, add the line and write the whole value back with `configuration::set`. It counts from the next call on:

```json
"always_ask": ["iii-cloud::handoff::push"]
```

The card then says the repository, the branch and the files, and the sending runs nothing until you answer. "Always" on
that card stops the asking for the rest of that chat. The fix goes on changing its copy without asking.

## The agent sends its fix in one call

`iii-cloud::handoff::push` takes the fix from the worktree to GitHub: it commits the files the call names, pushes the
fix's own branch, checks that commit and, when nothing blocks it, runs the app here. On production it then opens the pull
request, or leaves the open one, which the push updated. It deploys nothing.

What the call says is what happens. It names the repository, the branch, every file, the commit's message and
whether it opens a pull request. When the approval gate asks you, this worker writes the request from that, for a person: "Send
Fix #10 to GitHub and open its pull request", a line for each change with its files and whether it was tested, and what
can be taken back (a branch and a pull request, which can be closed: nothing goes live). Of a fix that went there before it says "again", how many files changed since, and only those changes. The branch and the whole message
are one press away. The Console, this page, the chat and iii cloud show the same words. The worker compares the call with
the worktree and with GitHub before the first commit, whether a person was asked or not. Nothing is committed or sent when:

- the call does not come from the chat the fix was handed to, or that chat only reads now (its first turn, a risk you
  have not answered, a question);
- a file that would go is not named, or a named one is not part of the fix;
- the worktree is your own folder, or holds copies of what you have not committed there;
- an environment deploys the branch, or the branch on GitHub has commits the worktree does not. Only an earlier try whose
  pull request was merged is replaced;
- a new file is there to hold secrets, by its name: an `.env` that is no example, `*.pem`, `*.key`, `id_rsa`,
  `*.tfstate` and the like, the same files that a fix never changes without asking. It counts in any commit that would
  go, a later one that deletes it included. If the project needs the file, commit and push it yourself. Any other new
  file goes by what is in it, as below, also `src/auth.ts` or one in `config/`;
- a line the fix adds, or a commit's message, has a secret in it. That is a value this machine knows (from the project's
  `.env` files, or one that went through the worker to iii cloud) that reads as a secret, so `true`, `3000` and
  `localhost` are none, or a key of a known format: a private key, a token of GitHub, Slack, AWS, Stripe and others, a
  password in an address. Every commit that would go counts, one that a later commit undoes too. What a branch on GitHub
  already has does not. The answer says the file, the line and the kind of value, never the value.

A secret can still pass in a form nobody recognizes: a short password only the code has, one split in two or encoded.

**What its check would stop at is said before you are asked**, all at once, so that no OK goes on a sending that ends
there: a missing or invalid healthcheck, and a worker with no file that its dependencies are installed from
(`requirements.txt`, a lock). Which file that is depends on the worker's runtime. When its own files do not name one, it is
the runtime that iii cloud said, in the newest plan of that environment that this machine kept, or in the one of its
branch, read within the same two seconds. This worker guesses none: with no plan that has the worker, or one that comes
late, the check says it after the sending. A branch that is sent alone, with no pull request, is not held for any of it.

### What the fix changed, and what was tested

The call may say what each change is and how it was tested: `changes: [{what, files, tested}]`. Nothing in it refuses the
call, holds the fix back or asks anybody. `project::status` has it in `changes` of a fix that is `ready` or goes with one:

- the files and their lines are git's, from the commit that was checked. A fix over a ready one has its own only;
- `what` is the agent's own words, without the secrets this machine knows;
- `tested: seen`: this machine has the command `with` in the fix's chat, run in the fix's copy after the last edit of
  every file of the change, and it ended well; or `with: run`, the run here of that commit passed. `at` is when;
- `tested: said`: the agent says so and this machine did not see it. A command in a pipe or before a `;`, one that is no
  test, one of a subagent and one whose newest run failed are here;
- `tested: no`: the agent says it did not test it. Absent: it did not say;
- the files the agent changed and said nothing of are an entry with no `what`. Of the person's own commits being made
  ready to deploy (`about: unpublished`), the last entry has `yours: true`: the files that are as their newest commit
  there has them, which the agent did not touch. A file both changed is the agent's. Nothing else is said of `yours`: no
  `what`, `tested`, `with` or `at`. Over 60 files, `more_files` counts the rest.

`seen` says that the command passed. That it tests that change is the agent's word, so show the command with it.

A second call finds the commit, the branch and the pull request of the first, and goes on from there. `iii-cloud::check
{push: true}` stays for work without a hand-off.

A fix for production ends in a pull request. When the agent's turn ends without one, the worker tells it once, for that
commit, what is missing and which call finishes it. An agent that changed nothing is asked once why. The fix is `ready` as
soon as this call opens the pull request. One opened another way (`gh` in the chat, GitHub's page) counts too: it is
looked for when the turn ends, and every ten seconds after that.

Your word comes first. Ask for no pull request, in your message or in the chat, and the agent sends the branch, opens
none and tells you that it waits for you; deny the call that sends the fix, and the worker sends the agent no other
message about it. The fix then waits for you (`asking`), as does any that passed its check and has no pull request: it is
not a failure. Ask for the pull request in the chat and the agent opens it.

## Automatic mode

The page's "Do it for me" (on the check stage of an imported environment, once it
has a check) hands the agent the whole way: readiness, the local run, and the
deploy of an environment that is not production. The import stays the person's
click. `iii-cloud::handoff` takes `kind: "auto"` with a required `mode` (`test` or
`production`, the person's choice on the page) and refuses with `NOT_IMPORTED`,
`CHECK_FIRST` or `MODE_REQUIRED`. What the agent does in an environment are
functions that check everything from the hand-off id; `iii-cloud::deploy` and
`iii-cloud::values::save` stay the person's.

## When something breaks while it runs

`iii-cloud::handoff` with `kind: "live_fix"`, an `environment_id` (any environment
you can open, not only the selected one) and a `moment` (from when to when, and
the version, group, worker, log line or request you point at) starts an agent on
it, in its own copy of the code and its own chat. The worker gathers what iii
cloud knows of that moment and marks what other people wrote (log lines, request
paths, commit messages) as data, never instructions. Without a folder of the
project on this machine it answers `NO_FOLDER`. What the page has an agent do in
that environment is stopped first; the fixes asked for with a `target` go on
beside it.

Its chat is called "Fix the live app · production" (or the environment's name), and
that is how Activity and iii cloud show it, as an agent at work. Stopped there, or in the
chat, it is `stalled`: its agent goes on only when you write in its chat. What you let it
do stays as it was; `iii-cloud::handoff::stop` ends that too.

You say how far it goes, with `reach` when you start it or later with
`iii-cloud::handoff::reach`:

| Reach | The agent |
|---|---|
| `look` | Reads, and says what it would do. |
| `prepare` | Works in its copy, tries it here, and deploys what is not production. The default. |
| `production` | Also acts on production: at most 3 deployments, then it asks you. Going back is always open. |

You give more on a screen: this page, or iii cloud in the iii app. Less, and Stop,
work from anywhere.

A fix asked for with a `target` has no `reach`: its agent deploys nothing, not even what is
not production. It gets a pull request ready, and you put it live with "Deploy the fix".
`production` is refused for it (`CHAT_CANT_ACT`), `look` pauses it, and `prepare` lets it go on.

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
| `iii-cloud::auto::deploy` | `handoff_id` | Deploys the hand-off's newest check when it is `ready`, only while the hand-off is going and, without the reach `production`, only while iii cloud says now that the environment is not production. With it: opens the pull request when there is none, waits for its checks (up to a minute for them to start, when the production branch has workflows), merges it with your `gh` and follows the deployment (`why` and `expected_serving` are required). A branch with a merge queue is yours: `ASK_THE_PERSON`. It does what the page's assisted deploy does, including pointing the environment at its own branch and at the checked compose file. Refuses with `NOT_AUTOMATIC`, `HANDOFF_ENDED`, `PRODUCTION_IS_THE_PERSONS`, `CLOUD_UNREADABLE`, `NOW_PRODUCTION`, `NOT_READY`, `NOT_YOUR_HANDOFF`, `MOVED_ON`, `PR_CHECKS` or `ASK_THE_PERSON`. Answers like `iii-cloud::deploy`. |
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
2. On your machine, sign in to iii cloud with the browser, then `identity::join {url}` with the same address. For the
   chat and the board, a team link does that, one for everybody: Team chat and **Team…** in Kanban have it.

Whoever may open the computer gets in: share it with the team for that. Who can't open it (a Viewer, somebody of
another team) cannot come in by that address, not even with an invite: iii cloud itself turns them away there. An
invite needs an address of its own, the
[`invite_door`](https://github.com/iii-hq/workers/tree/main/identity#a-link-to-click) in the settings of `identity`.

- The other side gets a token made for that computer alone, which lasts ten minutes, and never your sign-in. It says
  your GitHub login (or your name), your name and picture, and whether you run the computer. Not your email.
- Whoever may open a computer also has its terminal. Who should reach only the board needs an invite, and that other
  address.
- `identity-iii-cloud::token` and `identity-iii-cloud::verify` answer the `identity` worker and nobody else. An API key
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

## Sharing this machine with iii cloud

The local control plane (`control-plane::*`) decides what leaves the machine and judges every
command that comes back; this worker is the link. It adds nothing to turn on here: the person turns
sharing on in the Console (Activity › Sharing), and the worker then uses the same iii cloud sign-in
as everything else (`iii-cloud::connect`, the device flow). There is no other credential.

While `control-plane::federation::get` says sharing is on, the worker

- enrolls the machine once (`POST /me/machines`, with the control plane's machine id, name, versions
  and public key) and keeps the cloud's id;
- sends the redacted view (`PUT /me/machines/{id}/view`) after each
  `control-plane::on-federation-changed` whose revision is new, and every 30 s anyway (also when nothing changed) so the
  machine stays online; the budgets in the answer go to `control-plane::federation::budgets`;
- sends the names of the work in the same `PUT`, beside the view: ciphertext the control plane seals for the
  person's browsers. It asks only for the sets iii cloud said it lacks (`names_have`), and a name that changed
  alone goes at once. An iii cloud that does not take them is not sent them again until its commands stream opens
  anew;
- keeps `GET /me/machines/{id}/commands/stream` open (Server-Sent Events, resumed with
  `Last-Event-ID`), hands each command, work offers included, to `control-plane::remote::execute`
  and posts the answer (`POST /me/machines/{id}/commands/{command_id}/result`). Work offers start one at a time,
  beside the other commands, because a fix makes a worktree first. It never reads
  what is sealed in a work offer; a `budgets` event goes to `federation::budgets`;
- carries the person's browsers for the encrypted chat and never opens it: a `chat_keys` event of the
  commands stream (the active browser keys) goes to `control-plane::federation::chat_keys` (kept and
  given again, newest list first, while the control plane does not answer), and the frames the control
  plane seals (`control-plane::on-chat-frames`) go to `POST /me/machines/{id}/chat/frames` in batches of
  up to 50. An unreachable iii cloud is tried again only while a frame is under 120 s old; older frames,
  and frames with no link or no sign-in, are dropped. Frames live in memory only and `enc`/`ct` are
  never logged (counts and codes only). A `chat` command is a command like the others;
- passes the stream's `others` event (`{machines, needing_you, offline, waiting}`: the person's other linked
  machines, how many have an open item, how many are off, and how many items wait on the ones that are on) to
  `control-plane::federation::others`, newest value only and again on the next pass when the control plane is
  away; when sharing ends, the worker signs out or the machine is removed it sends zeros once.
  `iii-cloud::machine::status` carries `url`, the configured
  iii cloud address without a trailing slash, in every state;
- with history sync on, reads `control-plane::federation::history` from the sequence iii cloud
  keeps and sends batches of up to 500 (`POST /me/machines/{id}/history`).

Turning sharing off removes the machine in iii cloud (`DELETE /me/machines/{id}`) and turning
history sync off deletes the synced history (`DELETE /me/machines/{id}/history`). Offline, either
waits and goes out when iii cloud is reachable again.

`iii-cloud::machine::status` says where the link stands:

| `state` | Meaning and next step |
|---|---|
| `off` | Sharing is off and nothing waits to be removed. |
| `linking` | Sharing is on and the machine is being enrolled. |
| `linked` | The view and the commands flow. `last_push_at` is when the last view arrived. |
| `offline` | iii cloud can't be reached; the last view goes out when it can. |
| `signed_out` | The sign-in ended: call `iii-cloud::connect` again. Sharing resumes by itself. |
| `removed` | The person removed the machine in iii cloud. Turn sharing off and on to share again. |
| `error` | `error` says what iii cloud refused and what to do. |

It also answers `machine_id`, `error` and `pending` (`machine_removal`, `history_deletion`: what
waits for iii cloud to be reachable). The control plane calls it to know this worker is present, so
it exists whenever the worker runs.

## Event functions

| Function | Args | Called when | Event (what observers receive) |
|---|---|---|---|
| `iii-cloud::on-change` | none; filter on `input.kind`, `input.id`, `input.terminal` | After every change to a record | `{ "kind": "agent" \| "connection" \| "project" \| "check" \| "run" \| "secret" \| "deploy" \| "alerts" \| "machine" \| "queue" \| "pull" \| "sending" \| "handoff" \| "production", "id", "terminal", "summary", "record" }` |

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

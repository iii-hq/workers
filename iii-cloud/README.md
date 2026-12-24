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

- while the next one works, fails or is stopped, the ready one stays `ready`;
- when the next one is ready over it, that one has `carries` (the ids that go up with it), and the earlier one is
  `stopped`, `why: replaced`, with `goes_with`. Works again, stopped or failed, it gives the earlier one its `ready` back;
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
deployment has `fixes`, the ids of the failed ones it has the fix of. After a merge made on GitHub only the agent has it:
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
chat of the console, in iii cloud or in a channel. Off the page the message goes to the harness and not by this worker,
which hears it before each step of the chat (`iii-cloud::on-pre-generate`, an observer of
`harness::hook::on-pre-generate` for the chats of fixes alone, which waits 3 s at most) and tells the agent that the fix is
taken and waits in line. Only what the person typed counts: not an option they picked, nor what a worker sent. A turn with nothing else in
it is not of the fix of the chat: one that was `ready` stays so, and nothing is asked of its agent. Words that name no
failed deployment, more than one, or this chat's own are the agent's, and so is a question. An agent that the harness runs
in another program (Claude Code, for one) has no such step, and gets the words as they are.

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

One press of "Fix with your agent" on this machine, or of "Fix on <machine>" in iii cloud, is the OK for everything up to
an open pull request. An environment that is not production gets none: there the fix ends on its own branch, checked, and
you deploy it on the page. Two kinds of call then go on without asking:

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
with what is wrong and how to write it. So does a sending of a fix with nothing new to send: it has nothing the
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
- sending, once the person wrote anything to the agent since the press, changed the draft before sending it, or said no
  to a pull request. The fix goes on changing its copy, and what it sends waits for them. What the harness writes in
  the chat by itself (its skills changed, an event) is not the person's: the origin the harness gives the entry says
  so, never the text. An answer made only of options that the agent offered is not their words either, from whichever
  place they picked it: the harness delivers it under a key of its own and keeps what was picked. One with words of
  their own, a question skipped and a card dismissed are;
- "The whole way", which has other words beside its button. A problem of the check that the person hands over while it
  works goes to it, and the button says so: outside production it deploys;
- a fix nobody pressed for (the page starts one by itself after a failed check, or an agent asked for it).

**"Ask to check it again"** is such a press too. The deploy of a ready fix was refused for something its agent can put
right, as when the branch moved on, and the person asks for that in Needs you or in iii cloud. The worker writes the
message, once for each check however many times it is pressed (`iii-cloud::handoff::check_again`), and that fix goes on
without asking until the new check is made. Any other fix of the same chat stays as it was. Only the control plane of
this machine calls the function, for a press on a page of the console or from the person's own browser in iii cloud. On a
call that comes of a turn it is refused, so no agent renews what it may do. A press in iii cloud lasts while the person
lets their browsers act on this machine; if iii cloud also gave the work, its order has to stand as well.

What this worker writes in the chat by itself is not the person's word either, to any fix there: it keeps the key and
the hash of each message as it goes. What the person writes on the page goes by a key of the worker's too and is not
kept, and one that they add to while it waits in the queue is not what was kept: both are theirs.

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

- words other than the button's own ("Fix #41 in production.") are the person's, so the sending asks;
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
can be taken back (a branch and a pull request, which can be closed: nothing goes live). The branch and the whole message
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
- the files the agent said nothing of are the last entry, with no `what`. Over 60 files, `more_files` counts the rest.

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
`CHECK_FIRST` or `MODE_REQUIRED`. The agent's two powers are
functions that check everything from the hand-off id; `iii-cloud::deploy` and
`iii-cloud::values::save` stay the person's.

| Function | Args | Does |
|---|---|---|
| `iii-cloud::auto::deploy` | `handoff_id` | Deploys the hand-off's newest check when it is `ready`, only while the hand-off is going and iii cloud says now that the environment is not production. It does what the page's assisted deploy does, including pointing the environment at its own branch and at the checked compose file. Refuses with `NOT_AUTOMATIC`, `HANDOFF_ENDED`, `PRODUCTION_IS_THE_PERSONS`, `CLOUD_UNREADABLE`, `NOW_PRODUCTION` or `NOT_READY`. Answers like `iii-cloud::deploy`. |
| `iii-cloud::auto::fill` | `handoff_id`, `items: [{name, how: "generate" \| "placeholder"}]` | Test mode only, non-production only. The worker makes the value (32 random bytes as hex, or `iii-placeholder-not-a-real-value`), writes it as a secret and answers names only. Refuses the whole call for a name the compose file does not read, `IIICLOUD_*` or `III_*`, a database URL, a name iii cloud binds, or one already set in iii cloud or in a `.env` file here (`ALREADY_SET`). It stops part way with `NOT_FILLED` (naming what it wrote) when the environment becomes production, a name becomes set, or a write fails. The values card marks such a name until the person saves their own. |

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
| `iii-cloud::on-change` | none; filter on `input.kind`, `input.id`, `input.terminal` | After every change to a record | `{ "kind": "agent" \| "connection" \| "project" \| "check" \| "run" \| "secret" \| "deploy" \| "alerts" \| "machine" \| "queue" \| "pull" \| "sending", "id", "terminal", "summary", "record" }` |

`terminal` is true when a run or deploy finished, a secret was answered, or a
sign-in settled. A `project` event whose `record` is `null` says the project in
use was removed: nothing is selected. Notify an agent only on the end of something:

```bash
iii call harness::observe function_id=iii-cloud::on-change \
  filters='{"input.kind":{"$eq":"deploy"},"input.terminal":{"$eq":true}}'
```

The page observes the same function to stay live. Filter a deploy on its
`input.id`. A deploy replaced by the worker's own confirmation is not the end, one replaced by someone else's deployment ends with `replaced_by`, and `needs_action` means the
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

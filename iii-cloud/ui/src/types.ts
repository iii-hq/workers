// Copied from tech-specs/2026-11-iii-cloud-worker/spec.md §11; the golden
// schemas in iii-cloud/tests/golden/schemas are the source of truth.

import type { LogLine } from './follow'

export type WorkerError = {
  code: string
  message: string
  status?: number
  fix?: string
}

export type Status = {
  worker: { version: string; iii_version: string | null; cloud_engine: string | null }
  connection: Connection
  project: Project | null
  check: Check | null // the selected environment's latest
  /**
   * The latest check was made for a source the copy is no longer on (another branch, folder or file picked since):
   * Deploy refuses it (`SOURCE_CHANGED`) until the next check. Absent from older workers: false.
   */
  check_stale?: boolean
  /** Every kept check in short, of every environment, newest first; the whole record is `iii-cloud::check::get {id}`. */
  checks?: CheckSummary[]
  /** What is wrong with the selection itself: `PROJECT_DELETED`, `ENVIRONMENT_DELETED`. */
  problems?: WorkerError[]
  secrets: SecretRequest[] // open first, then the latest 20 resolved
  variables: {
    name: string
    type: 'secret' | 'variable' | 'builtin'
    status: 'set' | 'missing' | 'empty_default'
    required_by: string[]
  }[]
  pr: PullRequest | null
  pr_error: WorkerError | null
  deploys: Deploy[] // newest first, at most 20
  refreshed_at: string | null
  /** The worker set some of its local records aside when it started (an unreadable state file): where they went. */
  reset?: { at: string; sections: string[]; file: string } | null
  agent?: AgentRun | null
  handoff_brief?: HandoffBrief | null
  /** The worker's `auto_fix` setting; absent on an older worker (read as off: nothing starts by itself). */
  auto_fix?: boolean
  /** The worktree's compose files for the app file picker; `choosable` false says why in `issue`. */
  compose_files?: ComposeFile[]
  /** The same for `candidate`'s folder (an add-project step), also when iii cloud already has the repository. */
  candidate_compose_files?: ComposeFile[]
  /** Folders and cloud projects used before, newest first: never the current one, nor a folder that is gone. */
  recent_projects?: RecentProject[]
  /** A folder `project::resolve` read while another project is selected: Setup's add-project steps show it. `project::use` selects it and clears this. */
  candidate?: Project | null
  /** The names the person skipped for now (`values::skip`) in the selected environment, sorted. */
  skipped_values?: string[]
  /** The compose file the environment's work is on when it is not the environment's own; null: the environment's. */
  work_file?: string | null
  /** Every deploy still moving (`outcome: 'running'`, which includes `needs_action`), of every project and environment, newest first. `deploys` has only the selected environment's. */
  running_deploys?: RunningDeploy[]
  /** Every open hand-off on this machine (not stopped; a done one while its pull request is open), of every project
      and environment, newest first, each with `environment_id`, `path` and `cloud_project_id`. `agent` stays the
      selected environment's. */
  agents?: AgentRun[]
  /** The last refresh could not reach iii cloud: `refreshed_at` is when it last answered, not now. */
  refresh_error?: WorkerError | null
  /** The selected project's folder is gone from disk. The project in use is never in `recent_projects`, so this is where "Folder not found" comes from. Absent: it exists. */
  project_missing?: boolean
  /** The person's choice per console override of the selected environment (`override::choose`), by setting. Only
      choices made for the newest check's console and file values: a changed pair drops out. */
  override_choices?: Record<string, OverrideChoice>
  /** The cloud warning codes the person skipped for now (`problem::skip`) in the selected environment, sorted. */
  skipped_problems?: string[]
}

/** A deploy still moving, with where it was made from. A field is null when the worker never knew it (a deploy it first saw in another session). */
export type RunningDeploy = {
  deploy: Deploy
  cloud_project_id: string | null
  project_name: string | null
  repository: string | null
  environment_name: string | null
  /** The local folder it was made from: `project::use {path, environment_id: deploy.environment_id}` goes back to it. */
  path: string | null
}

/** One `recent_projects` entry: `iii-cloud::project::use {path, cloud_project_id, environment_id, mode}` takes it up again, no `resolve` first. */
export type RecentProject = {
  path: string
  /** The folder is no longer at `path` (moved or deleted): kept so the page can say so; Remove forgets it. */
  missing?: boolean
  repository: string
  cloud_project_id: string
  cloud_project_name: string
  team_id?: string | null
  team_name?: string | null
  environment_id?: string | null
  environment_name?: string | null
  mode?: 'worktree' | 'checkout'
  used_at?: string
}

export type ComposeFile = {
  path: string
  choosable: boolean
  suggested_environment: string | null
  issue: string | null
  /** Its containers, as the file on this machine says (else as iii cloud lists them); null when neither knows. */
  workers?: number | null
  /** The file on this machine has a `cloud:` section. */
  has_cloud_block?: boolean
}

// iii cloud's answers the page reads (cloud-v1.yaml), only the fields it uses.
export type CloudDeployment = {
  id: string
  number: number
  environment_id: string
  type: string
  status: 'queued' | 'in_progress' | 'needs_action' | 'ready' | 'failed' | 'replaced' | 'canceled'
  /** The one that serves the environment. */
  current: boolean
  commit: { sha: string; branch?: string; message?: string }
  triggered_by: { user_id: string | null; api_key_id: string | null }
  /** The deployment a rollback brings back (`type: 'rollback'`); null for any other. */
  rollback_of?: string | null
  created_at: string
  started_at?: string | null
  finished_at: string | null
  /** The cloud's stages with their times; the list carries them. */
  stages?: {
    name: string
    status: string
    detail?: string | null
    started_at: string | null
    finished_at: string | null
  }[]
}
/** `/logs`, newest first. */
export type CloudLogPage = { lines: LogLine[]; next_cursor?: string | null }
export type DeploymentList = { deployments: CloudDeployment[]; next_cursor?: string | null }
export type Members = { members: { user: { id: string; email: string; name?: string; github_login?: string } }[] }

export type Connection = {
  status: 'signed_out' | 'waiting' | 'connected' | 'expired' | 'error'
  method: 'browser' | 'api_key' | null
  cloud_url: string
  user: { id: string; email: string; name: string | null } | null
  teams: { id: string; name: string; slug: string; role: string }[]
  api_key: { secret: string; team_id: string; environment_id: string } | null
  device: { user_code: string; verification_uri: string; expires_at: string } | null
  expires_at: string | null
  error: WorkerError | null
}

export type Project = {
  path: string
  repository: string // owner/name
  checkout: {
    branch: string | null
    head: string
    changed_files: string[]
    ahead: number
    /** The checkout's commits the selected environment does not serve, newest first; null when unknown. */
    not_served?: CommitLine[] | null
    /** Local branches and origin's, newest commit first, at most 30 (a local one hides its origin twin); read on refresh. */
    branches?: BranchRef[]
  }
  team: { id: string; name: string; slug: string } | null
  teams: { id: string; name: string; slug: string }[] // when team is null
  cloud_project: { id: string; name: string; slug: string } | null
  /** The repository's default branch: an assisted environment on it moves to its own branch on its first deploy. */
  default_branch?: string | null
  /** Every cloud project of this repository (more than one: the person picks). */
  cloud_projects?: CloudProjectChoice[]
  /** Projects of the person's other repositories: shown, never usable with this folder. */
  other_cloud_projects?: { id: string; name: string; repository: string }[]
  environment: {
    id: string
    name: string
    production: boolean
    branch: string
    manifest: string | null
    url: string | null
  } | null
  environments: { id: string; name: string; production: boolean; branch: string }[]
  importable: {
    team_id: string
    repository_id: number
    manifests: ComposeFile[]
  } | null
  github_access: boolean | null
  workspace: {
    mode: 'worktree' | 'checkout'
    path: string
    branch: string
    /** `project::use {from: 'checkout'}`: the last commit taken from the checkout; later ones are the agent's. */
    from_head?: string | null
    /** The branch `use {from: 'checkout', source}` took instead of the checkout's HEAD; null: the checkout's HEAD. */
    source?: string | null
    /** The commit `source` (else the checkout's HEAD) pointed at when the worktree was prepared. "Moved since" compares it with the source's tip now: `checkout.branches[].sha` of `source`, or `checkout.head`. */
    source_sha?: string | null
  } | null
  /** Only in `project::use`'s answer: the `environment_id` asked for, no longer listed, so the default environment was taken. */
  fell_back_from?: string | null
}

/** A branch `use {from: 'checkout', source: name}` can take. */
export type BranchRef = {
  /** `main`, or `origin/feature-x` for one only on origin. */
  name: string
  remote: boolean
  sha: string
  committed_at: string
  /** Commits the selected environment's branch doesn't have; null when its branch isn't on origin. */
  ahead: number | null
  /** The selected environment deploys this branch. */
  is_env_branch: boolean
}

export type Problem = {
  id: string // sha1(source, code, file, line), stable across checks
  source: 'cloud_plan' | 'check_here'
  code: string
  cloud_code: string | null
  severity: 'block' | 'warn' | 'info'
  owner: 'agent' | 'person' | 'none'
  title: string
  detail: string | null
  file: string | null
  line: number | null
  excerpt: { start_line: number; lines: string[] } | null
  fix: string | null
  /** The person skipped its name for now (`values::skip`). `EMPTY_DEFAULT_VARIABLE` then has severity `info`; `SECRET_MISSING` stays `block` (iii cloud needs a value, even an empty one). */
  skipped?: boolean
  /** The variable a value problem is about (`SECRET_MISSING`, `EMPTY_DEFAULT_VARIABLE`, `LOCAL_VARIABLE_UNSET`). */
  variable?: string | null
}

/** `iii-cloud::check`'s request. `from_page`: the person asked for it on this page (the worker wakes a waiting agent only for such a check). */
export type CheckRequest = {
  run?: boolean
  push?: boolean
  manifest?: string | null
  from_page?: boolean
  /** With `run`: run again even when a passed run of the same commit, file, engine and environment exists. */
  force?: boolean
}

export type Check = {
  id: string
  environment_id: string
  commit: string
  base: string // env branch head when checked
  checked_at: string
  duration_ms: number
  plan: {
    status: 'clean' | 'blocked' | 'not_pushed' | 'commit_not_planned' | 'unavailable'
    fingerprint: string | null
    digest: string | null
    blocking: number
    warnings: number
    at_least: boolean
    confirmations: {
      resources: { kind: string; alias: string; binding: string | null; tier: string | null }[]
      overrides: { setting: string; console: unknown; file: unknown }[]
    }
    web_candidates: unknown | null
    error: WorkerError | null
    /** What the plan runs; null without a plan. */
    summary?: PlanSummary | null
  }
  here: { problems: number; iii_version: string | null; accepts_cloud_block: boolean }
  problems: Problem[] // cloud plan first, then the checks here
  run: Run | null
  ready: boolean
  /** The worker's `is_deployable`: the plan accepts it and nothing here blocks it, the run-only checks aside. */
  deployable?: boolean
  report: string
  /** The compose file it was checked with; deploying it switches the environment when it is another one. */
  manifest?: string | null
  /** The hand-off whose agent asked for it; null for the page's own checks. */
  handoff_id?: string | null
  /** `base..commit`, newest first, at most 50; empty when the base was not read or the commit is not here. */
  commits?: CommitLine[]
}

export type PlanSummary = { workers: number; groups: string[] }

export type CommitLine = { sha: string; message: string }

/** A check in short (`Status.checks`). */
export type CheckSummary = {
  id: string
  environment_id: string
  commit: string
  checked_at: string
  /** The plan and the checks here; a run's time is in its stages. */
  duration_ms: number
  ready: boolean
  /** Problems someone acts on (owner `agent` or `person`). */
  problems: number
  handoff_id: string | null
  manifest: string | null
}

export type Stage = {
  name: 'install' | 'build' | 'release' | 'compose_up' | 'workers' | 'routes' | 'healthcheck'
  status: 'pending' | 'running' | 'passed' | 'failed' | 'skipped'
  detail: string | null
  duration_ms: number | null
}

export type Run = {
  id: string
  check_id: string
  commit: string
  engine: string
  status: 'running' | 'passed' | 'failed'
  started_at: string
  finished_at: string | null
  stages: Stage[]
  workers: { ready: number; total: number }
  routes: { count: number; prefix: string | null }
  healthcheck: { path: string; status: number | null } | null
  not_covered: string[]
  /** The workers stage went a minute with no new worker: who it waits for. The run is still `running`. */
  waiting_on?: { containers: string[]; since: string } | null
  /** The tracked files the run rewrote and the worker put back as committed (at most 500). */
  restored?: string[]
  /** The untracked files the run created, moved into the run's `left/` folder (at most 500). */
  moved?: string[]
  /** The copies under `left/` were written with the run's secret values replaced. */
  left_redacted?: boolean
  /** The commit's run had already passed and this answer is that run. A worker that does not send it: false. */
  reused?: boolean
  log_tail: string[]
  /** Where the run's whole redacted log is, on this machine. */
  log_path?: string | null
  error: {
    stage: Stage['name']
    code: string
    message: string
    /** Whose the failure is, as the worker judges it (absent from an older shape). */
    owner?: 'agent' | 'person' | 'interrupted' | 'replaced'
    /** A person-owned blocking problem is open: the worker would not send this failure to the agent. */
    withheld?: boolean
  } | null
}

export type SecretRequest = {
  id: string
  environment_id: string
  name: string
  description: string
  mode: 'ask' | 'not_needed'
  state: 'waiting' | 'set' | 'left_empty' | 'noted' | 'failed'
  cloud: 'set' | 'skipped' | 'failed' | null
  local: 'set' | 'skipped' | null
  asked_at: string
  resolved_at: string | null
  error: WorkerError | null
  /** Asked for a database URL the person chose to keep outside iii cloud. */
  external: boolean
  /** Where the value goes: the workspace, environment and team the request was asked for. */
  target?: { workspace: string; env: Project['environment']; team_id: string } | null
}

export type PullRequest = {
  number: number
  url: string
  title: string
  state: 'OPEN' | 'MERGED' | 'CLOSED'
  head: string
  head_sha: string
  base: string
  body: string
  checks: 'none' | 'pending' | 'passing' | 'failing'
  mergeable: string | null
  main_moved: boolean
}

export type Deploy = {
  id: string
  number: number
  environment_id: string
  commit: { sha: string; message: string | null }
  type: string
  status: 'queued' | 'in_progress' | 'needs_action' | 'ready' | 'failed' | 'replaced' | 'canceled' | 'gone'
  status_detail: string | null
  stages: {
    name: string
    status: string
    detail: string | null
    started_at: string | null
    finished_at: string | null
  }[]
  release_row: { status: 'pending' | 'running' | 'passed' | 'failed'; duration_ms: number | null } | null
  outcome: 'running' | 'ready' | 'failed' | 'no_route' | 'canceled' | 'replaced'
  error: { stage: string; worker: string | null; code: string; hint: string; action: string | null } | null
  log_tail: string[]
  pr: number | null
  replaced_by: string | null
  approved_by_worker: boolean
  checked_ready: boolean
  created_at: string
  finished_at: string | null
  console_url: string
  /** Started in the iii cloud console, not by this worker. */
  from_console?: boolean
  /** Why it failed, in words, with the log lines of the failing stage. */
  failure?: DeployFailure | null
  /** The check this worker deployed; null for a deployment made elsewhere. */
  check_id?: string | null
}

export type DeployFailure = {
  code: string
  stage: string
  worker: string | null
  title: string
  hint: string | null
  log_tail: string[]
  /** The command exited without printing an error. */
  silent?: boolean
  /** The release command from the manifest, for a release failure. */
  release_command?: string | null
  /** iii cloud's read-only diagnosis of the failure: a lead, not proof. */
  diagnosis?: Diagnosis | null
}

export type Diagnosis = { cause: string; next_step: string; evidence: string[] }

export type ChangeKind = 'connection' | 'project' | 'check' | 'run' | 'secret' | 'deploy' | 'agent' | 'alerts'

/** What iii cloud says while the person works elsewhere (`iii-cloud::alerts`): one per event that needs a look. */
export type AlertKind = 'failed' | 'needs_action' | 'engine_restarting' | 'engine_down' | 'crashloop'
export type CloudAlert = {
  /** The event's: a dismissed id does not come back. */
  id: string
  environment_id: string
  /** To open it when it is not the selected project. */
  cloud_project_id?: string | null
  project: string
  environment: string
  kind: AlertKind
  deployment?: { id: string; number: number } | null
  title: string
  detail: string
  at: string
}
export type Alerts = { alerts: CloudAlert[] }

/** `iii-cloud::site::preview`: what the environment's address answers (`framable`: it lets another page frame it). */
export type SitePreview = { url: string; status: number; framable: boolean; title: string | null; image: string | null }

export type ChangeEvent = {
  kind: ChangeKind
  id: string
  terminal: boolean
  summary: string
  record: Connection | Project | Check | Run | SecretRequest | Deploy | AgentRun | Alerts
  /** Grows with every event: events can arrive out of order, and an older one than a record's last is dropped. */
  rev?: number
}

// The agent's live hand-off (`status.agent`), from `iii-cloud::handoff`.
export type AgentState = 'starting' | 'working' | 'waiting_for_you' | 'waiting' | 'stalled' | 'done' | 'stopped'

export type AgentRun = {
  handoff_id: string
  session_id: string | null
  state: AgentState
  started_at: string
  last_activity_at: string | null
  steps: number
  current: string | null
  question: string | null
  /** Where `question` comes from: a real ask of the agent's session, or a text the worker makes from the check's open problems that are the person's. */
  question_source?: 'agent' | 'check'
  /** Problem ids the agent is on right now (empty: unknown, never guess). */
  working_on?: string[]
  /** What the hand-off was for: where the row belongs on the page. */
  kind?: HandoffKind
  /** A short plain line about what it is doing. */
  note?: string | null
  /** What it waits for when `state` is `waiting` (a wake it armed): "the run here to end". */
  waiting_for?: string | null
  /** The items this hand-off covers (`Problem.id`s, `local_run`); empty or absent: all of them. */
  problem_ids?: string[]
  /** The message waits in a chat for the person to send it: while `starting`, the agent has not begun. */
  draft?: boolean
  /** The worker could not read the agent's chat for a while: `state` is the last one it heard (at `last_activity_at`), not a current one. */
  unreachable?: boolean
  /** This machine's harness has no way to read an agent's chat (its chat functions are missing: an older harness).
      Never counted as `unreachable`: the state is what the hand-off itself last recorded. */
  chat_unsupported?: boolean
  /** In `Status.agents`, on a done hand-off: `true` when its pull request is known to be open ("PR #N waits for you").
      Absent when the worker can't tell (another project's pull request): it is listed for 24 h after the agent
      finished, and the page may say only that the agent finished. */
  pr_open?: boolean
  /** The environment the hand-off is for (also on every `agent` change event, so a page drops another environment's). */
  environment_id?: string
  /** The project folder the hand-off is for (in `Status.agents`). */
  path?: string
  /** The iii cloud project the hand-off is for (in `Status.agents`). */
  cloud_project_id?: string | null
}

export type HandoffKind = 'ready' | 'deploy_fix' | 'pull_request' | 'import' | 'auto'
/** What the person chose for an automatic hand-off: `test` (just see the deploy work) or `production` (production-ready). */
export type AutoMode = 'test' | 'production'
/** How the agent had the worker fill a name (`iii-cloud::auto::fill`). */
export type AutoHow = 'generate' | 'placeholder'
/** `iii-cloud::project::forget` answer: without `confirm`, what would be deleted. */
export interface ProjectForgotten {
  removed: boolean
  worktrees: string[]
  branches: string[]
  /** Work only this machine holds: in a worktree (its folder) or on a branch with none. */
  unsaved: { place: string; files: number; commits: number }[]
  agent_working: boolean
}

export type HandoffResult = {
  id: string
  marker: string
  /** The worker put the text into the agent's own chat: no new chat is needed. */
  delivered?: boolean
  /** The worker already had this hand-off open: it delivered the text itself; never start another chat. */
  reused?: boolean
  /** With `reused`: the worker put the latest check's problems and failed run into that chat (false: it could not, tell it there). */
  sent?: boolean
  /** With `reused`: the agent has a real question open; nothing was sent, the person answers it first. */
  asks?: boolean
  session_id?: string | null
}

export type BriefProblem = {
  /** The problem's code and owner, as the worker sends them (absent from an older brief). */
  code?: string | null
  owner?: 'agent' | 'person' | 'none'
  title: string
  file: string | null
  line: number | null
  detail: string | null
  fix: string | null
}

/** Everything the agent needs for a hand-off (`status.handoff_brief`); the chat text stays one sentence. */
export type HandoffBrief = {
  handoff_id: string
  team_id?: string
  environment_id?: string
  checked_at?: string | null
  kind: HandoffKind
  repository: string | null
  project: string | null
  worktree: { path: string; branch: string } | null
  checkout_path: string | null
  check_id: string | null
  commit: string | null
  agent_problems: BriefProblem[]
  person_problems: BriefProblem[]
  /** The items this hand-off covers (`Problem.id`s, `local_run`); empty or absent: all of them. */
  problem_ids?: string[]
  deploy: {
    id: string
    stage: string | null
    worker: string | null
    code: string | null
    title?: string | null
    hint: string | null
    log_tail: string[]
    /** The release command from the manifest, when the failure is the release's. */
    release_command?: string | null
    silent?: boolean
    diagnosis?: Diagnosis | null
  } | null
  next_step: string
  /** What an automatic hand-off may do (`kind: 'auto'` only); `mode` null: the person has not chosen yet. */
  auto?: { mode: AutoMode | null; may_deploy: boolean; may_fill: boolean } | null
  /** Not production: an assisted deploy, no pull request; the person's deploy sends the checked commit to the environment's own branch. (The page decides the way from `production`, not from this.) */
  pushes_directly?: boolean
}

/** A cloud project that uses this repository, with its environments (the person may pick any). */
export type CloudProjectChoice = {
  id: string
  name: string
  slug: string
  team?: { id: string; name: string } | null
  environments?: {
    id: string
    name: string
    production?: boolean
    branch: string
    manifest?: string | null
    deleted?: boolean
    /** Its branch's head on origin, read on refresh; null when unknown. */
    head?: string | null
  }[]
  created_at?: string | null
  last_deployment_at?: string | null
  /** Core drops deleted ones; the page guards anyway. */
  deleted?: boolean
}

/** `iii-cloud::values {manifest?, from?}`: the names the compose file reads, and where each value can come from. Never a secret's value. */
export type Values = {
  environment_id: string
  environment: string
  manifest: string
  read_from: 'workspace' | 'checkout'
  /** `unreadable`: iii cloud's variables could not be read; every `in_cloud` is `unknown`. */
  cloud: 'read' | 'unreadable'
  /** `api_key`: an API key can't write values. `role`: production's values take Owner or Admin. */
  save: 'ok' | 'api_key' | 'role'
  items: ValueItem[]
}

export type ValueItem = {
  name: string
  /** `${X}` | `${X:-}` | `${X:-v}` */
  need: 'required' | 'optional' | 'has_default'
  /** The file's literal default; "" for `${X:-}`; null for `${X}`. */
  default: string | null
  type: 'secret' | 'variable'
  /** Shaped like a database URL: iii cloud makes the database. */
  database: boolean
  containers: string[]
  line: number | null
  in_cloud: 'set' | 'unset' | 'unknown'
  /** Only a set variable's value in iii cloud; never a secret's. */
  value: string | null
  updated_at: string | null
  asked: { request_id: string; description: string } | null
  /** In preselect order: the UI takes the first with `preselect: true`. A row set in iii cloud, a `database` row or an `invalid_name` row has none. */
  suggestions: Suggestion[]
  /** Why iii cloud can't store this name (lower case, say): nothing is preselected and `values::save` refuses the row with `INVALID_REQUEST`. */
  invalid_name?: string
  /** Whether the run here has a value: in its `.env` (`set`), from an env file of your folder (`from_file`, see `here_file`), nowhere (`unset`, `LOCAL_VARIABLE_UNSET`), or none needed: a default, or a name the compose file doesn't read (`not_needed`). */
  here?: 'set' | 'from_file' | 'unset' | 'not_needed'
  /** With `here: 'from_file'`: the file, such as `api/.env.test`. */
  here_file?: string | null
  /** The person skipped it for now (`values::skip`): the run here gives it `""`, and its problems say `skipped`. */
  skipped?: boolean
  /** The agent had the worker fill it (test mode): until the person saves their own value, it is not a real one. */
  filled_by_agent?: AutoHow | null
}

export type Suggestion =
  | { source: 'env_file'; file: string; preselect: boolean; local: boolean }
  /** `preselect` is false only on a row set in iii cloud, a `database` row or an `invalid_name` row. */
  | { source: 'env_url'; url: string; preselect: boolean }
  | { source: 'copy'; environment_id: string; environment: string; preselect: false }

/** One name of `iii-cloud::values::save`'s `items`: where its value comes from. */
export type SaveItem =
  | { name: string; from: 'typed'; type: 'secret' | 'variable'; value: string }
  | { name: string; from: 'env_file'; type: 'secret' | 'variable'; file: string }
  /** Written as a variable. */
  | { name: string; from: 'env_url' }
  /** Written as the variable `""`. */
  | { name: string; from: 'leave_empty' }
  | { name: string; from: 'copy'; environment_id: string }

/** What `iii-cloud::values::skip` answers: the environment's skipped names after the call, sorted. */
export type ValuesSkipped = { environment_id: string; names: string[] }

export type ValuesSaved = {
  environment_id: string
  results: { name: string; ok: boolean; error?: WorkerError }[]
}

/** `iii-cloud::override::choose`: the page's own. `file`: the file's value wins at deploy (the deploy already does
    that); `console`: the person wants the console's kept, which takes a change to the file. */
export type OverrideChoice = 'file' | 'console'

/** `iii-cloud::config::import`: the page's own. Copies the compose file's local config folder (the `configuration`
    worker's `fs` adapter `directory`, from the person's folder) into the environment's console config. A dry run
    writes nothing; applying needs the dry run's `version`. */
export type ConfigImport = { environment_id: string; dry_run: boolean; expected_version?: number | null }

export type ConfigImported = {
  environment_id: string
  /** The config folder, from the repository root (`api/config`). */
  directory: string
  /** The config version the dry run read (send it back as `expected_version`), or the one the apply made. */
  version: number
  /** False for a dry run. */
  applied: boolean
  /** iii cloud has unapplied console edits for this environment: applying is refused until they're applied or dropped there. */
  draft_changed: boolean
  workers: ConfigImportWorker[]
  /** Files of the folder not copied, and why. */
  skipped: { file: string; reason: ConfigSkipReason }[]
}

export type ConfigImportWorker = {
  /** The container key iii cloud keeps the config by. */
  worker: string
  /** The file, from the repository root. */
  file: string
  /** The fields copied, as dotted keys. `value` only in a dry run's preview; null once applied. Lists stay JSON. */
  fields: { key: string; value: unknown }[]
  /** Secret-looking keys or credential-looking values, by key only: set a secret and write `${NAME}` in iii cloud. */
  left_out: string[]
  /** Keys iii cloud or the compose file set, which the console can't change. */
  set_elsewhere: string[]
}

/** `not_a_worker`: no container iii cloud runs has that config entry; `not_a_plain_file`: a link or outside the
    repository; `too_large`: over 1 MiB; `unreadable`: not a configuration entry (`id`, `name`, `description`, `value`). */
export type ConfigSkipReason = 'not_a_worker' | 'not_a_plain_file' | 'too_large' | 'unreadable'

/** `GET .../deployments/{id}/diagnoses` (assistant.diagnoses_latest): iii cloud's read-only diagnosis of a failed deployment. */
export type DiagnosisLocator =
  | { kind: 'log'; timestamp_ns: number; source: string; worker: string | null }
  | { kind: 'file'; commit: string; path: string; lines: { start: number; end: number } }
  | { kind: 'event' | 'commit' | 'health' }
export type DiagnosisEvidence = {
  id: string
  observed_at: string
  locator: DiagnosisLocator
  excerpt: string | null
}
export type DiagnosisView = {
  diagnosis: {
    diagnosis: {
      state: 'working' | 'done' | 'failed'
      result:
        | { kind: 'likely_cause'; cause: { text: string; evidence_ids: string[] }; next_step: string }
        | { kind: 'no_likely_cause'; next_step: string }
        | null
    }
    evidence: DiagnosisEvidence[]
  } | null
}
/** `GET .../variables`: names only here, never a value. */
export type VariableNames = { variables: { name: string }[] }

/** `GET /health`: each worker's readiness and restarts, and the restart, crashloop, scale and engine events. */
export type Health = {
  status: 'healthy' | 'degraded' | 'down' | 'stopped'
  checked_at: string
  workers: { worker: string; ready: boolean; group?: string; restarts?: number; crashloop?: boolean }[]
  events?: {
    at: string
    type: 'restart' | 'crashloop' | 'scale' | 'engine_restart'
    group?: string
    worker?: string
    detail: string
  }[]
}

/** `GET /machines`, the groups only: what runs where, and at what size. `workers` is what the deploy saved, `current_workers` what runs. */
export type Machines = {
  groups: {
    name: string
    workers: string[]
    current_workers: string[] | null
    effective_size: string | null
    size: string
    replicas: { min: number; max: number; current: number }
  }[]
  /** What the team's plan allows: how many groups, replicas per group, and the sizes. */
  limits?: { groups: number; replicas_per_group: number; sizes: string[] }
}

/** One issue of a cloud plan (`GET /plan`); `block` stops a deploy. */
export type PlanIssue = {
  code: string
  kind?: string
  severity: string
  location?: { file?: string; line?: number; path?: string } | null
  context?: { message?: string } | null
  message?: string | null
  hint?: string | null
}
/** `GET /plan`: the plan of the environment's branch head, computed without side effects. */
export type CloudPlan = {
  can_deploy: boolean
  plan: {
    issues: PlanIssue[]
    deploy_issues?: PlanIssue[]
    source?: { branch?: string; commit?: string; manifest?: string; detected_manifests?: string[] }
  }
}
/** `GET /logs/histogram`: lines per level, in buckets of `step_seconds` (7 days by default). */
export type LogHistogram = {
  step_seconds: number
  buckets: { start: string; error: number; warn: number; info: number; debug?: number }[]
}
/** `GET /resources`: what iii cloud made for the environment (a database, state). */
export type Resources = {
  resources: { id: string; kind: string; alias: string; status: string; tier?: string | null; used_by?: string[] }[]
}
/** `GET /domains`: the environment's own domains. */
export type Domains = { domains: { id: string; hostname: string; status: string }[] }
/** `GET /projects/{id}/activity`: who did what, newest first. */
export type Activity = {
  entries: {
    id: string
    at: string
    type: string
    summary: string
    environment_id: string | null
    actor: { id: string | null; name: string; type: string }
  }[]
  next_cursor: string | null
}

/** `GET /deployments/{id}/rollback`: what a rollback to that deployment brings back, and what it doesn't. */
/** `GET /commits`: the environment's branch, newest first. `author` is a name, never an address. */
export type CloudCommit = { sha: string; message: string; author?: string | null; committed_at: string }
export type CommitFeed = { commits: CloudCommit[] }
/** `GET /config/versions`, newest first: the config each deployment ran with. */
export type ConfigVersions = { versions: { number: number; deployment_id?: string | null }[] }
/** `iii-cloud::promote`: the pull request from one environment's branch into another's. `created`: false when one was already open. */
export type Promoted = { number: number; url: string; title: string; head: string; base: string; created: boolean }

export type RollbackPreview = {
  target: { id: string; number: number; commit: string }
  returns: string[]
  stays: string[]
  side_effects: string[]
  queue: string | null
}

/** `iii-cloud::propose`'s answer: what the agent prepared for the person to confirm. Nothing was changed. */
export type ProposalDeployment = {
  id: string
  number: number
  sha: string
  message: string | null
  status: string
  finished_at: string | null
}
export type Proposal = {
  action: 'rollback' | 'cancel' | 'retry'
  environment_id: string
  environment: string
  project: string
  deployment: ProposalDeployment
  /** What the environment serves now; null when nothing is live. */
  serving: ProposalDeployment | null
  /** A rollback's preview; null for cancel and retry. */
  preview: { returns: string[]; stays: string[]; side_effects: string[]; queue: string | null } | null
}

/** One compact line of the agent's chat (`iii-cloud::agent::feed`), secrets redacted. */
export type FeedLine = { id: string; role: 'agent' | 'person' | 'tool'; text: string; path?: string }

/** A question of the agent's that is open, with its choices; `recommended` is the agent's own preference. */
export type FeedAsk = {
  question_id: string
  question: string
  choices: { label: string; description?: string; recommended: boolean }[]
  /** One question, one pick: the mini chat can answer it; any other is answered in the chat. */
  answerable: boolean
  /** The ask's other questions, read-only: an ask with more than one question is answered in the chat. */
  more?: { question: string; choices: { label: string; description?: string; recommended: boolean }[] }[]
}

export type AgentFeed = { session_id: string | null; lines: FeedLine[]; asks: FeedAsk[] }

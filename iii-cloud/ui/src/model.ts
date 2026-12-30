import { formatDuration, formatRelative, unwrapEnvelope } from '@iii-dev/console-ui/format'
import { clock, SEND_IT, shortDate } from './asked'
import type { BarPart } from './StageBar'
import type {
  AgentRun,
  AgentState,
  AutoMode,
  Check,
  CloudDeployment,
  Connection,
  Deploy,
  DeploymentList,
  HandoffKind,
  Health,
  HeldCall,
  Members,
  Problem,
  Run,
  Sends,
  Stage,
  Status,
  WorkerError,
} from './types'

export const PAGE_ID = 'iii-cloud'
export const EVENTS_FN = 'iii::iii-cloud-ui::events'
export const CALL_IDS = ['connect', 'check', 'secret', 'deploy', 'watch', 'propose'].map((n) => `iii-cloud::${n}`)

export const sha7 = (sha: string | null | undefined) => sha?.slice(0, 7) ?? ''

/**
 * What a deploy takes from, in running text: the branch the person works on, else the folder's, else the commit.
 * The worker's own `iii-cloud/ready-*` branch is never named: it reads "<env>'s branch".
 */
export function sourceLabel(s: Status, env: string): string {
  const p = s.project
  const own = (b: string | null | undefined) => (b && !b.startsWith('iii-cloud/ready-') ? b : null)
  const label = own(p?.workspace?.source) ?? own(p?.checkout.branch)
  return (
    label ??
    (p?.workspace?.source || p?.checkout.branch ? `${env}'s branch` : p ? sha7(p.checkout.head) : 'your folder')
  )
}
export const ago = (iso: string | null | undefined) => {
  const r = iso ? formatRelative(iso) : ''
  return r === 'just now' ? r : r ? `${r} ago` : ''
}
/** "just now", "12 min ago", "2 h ago", then the short date: how long ago, for a line that must be true when read. */
export function agoWords(iso: string | null | undefined, now = Date.now()): string {
  if (!iso) return ''
  const mins = Math.floor((now - Date.parse(iso)) / 60_000)
  if (Number.isNaN(mins)) return ''
  if (mins < 1) return 'just now'
  if (mins < 60) return `${mins} min ago`
  if (mins < 24 * 60) return `${Math.floor(mins / 60)} h ago`
  return shortDate(iso)
}
export const duration = (ms: number | null | undefined) => (ms == null ? '–' : formatDuration(ms))

/** `cloud.iii.dev/device` out of the verification URI (never carries the code). */
export function deviceLabel(uri: string): string {
  try {
    const u = new URL(uri)
    return `${u.host}${u.pathname.replace(/\/$/, '')}`
  } catch {
    return uri
  }
}

const UUID = /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/gi
/** `<team_id>/<environment_id>`, or the two UUIDs separated by anything. */
export function parseEnvironmentIds(text: string): { team_id: string; environment_id: string } | null {
  const ids = text.match(UUID)
  return ids && ids.length === 2 ? { team_id: ids[0], environment_id: ids[1] } : null
}

export const isConnected = (c: Connection) => c.status === 'connected'

export const needsConnect = (s: Status) => !isConnected(s.connection)
export const needsProject = (s: Status) => !s.project?.workspace

/** The selected cloud project is safe to talk about here: every local and cloud record names the same environment. */
export function hasAgentContext(s: Status, environmentId?: string): boolean {
  const p = s.project
  const env = p?.environment
  if (!isConnected(s.connection) || !p?.workspace || !p.cloud_project || !env) return false
  if (environmentId && environmentId !== env.id) return false
  if (s.check && s.check.environment_id !== env.id) return false
  if (s.agent?.environment_id && s.agent.environment_id !== env.id) return false
  return !s.agent?.cloud_project_id || s.agent.cloud_project_id === p.cloud_project.id
}

export function envName(s: Status): string {
  const p = s.project
  if (!p?.environment) return ''
  return p.cloud_project ? `${p.cloud_project.name} · ${p.environment.name}` : p.environment.name
}

export function envSlug(s: Status | null, environmentId?: string): string {
  const p = s?.project
  if (p?.cloud_project && p.environment && (!environmentId || p.environment.id === environmentId)) {
    return `${p.cloud_project.name}/${p.environment.name}`
  }
  return environmentId ?? ''
}

export function planLine(c: Check): string {
  const p = c.plan
  if (p.status === 'unavailable') return "iii cloud's plan: unavailable"
  if (p.status === 'not_pushed') return "iii cloud's plan: commit not pushed"
  if (p.status === 'commit_not_planned') return "iii cloud's plan: waits for the merge"
  return p.blocking
    ? `iii cloud's plan: ${p.blocking} to fix${p.at_least ? ', at least' : ''}`
    : "iii cloud's plan is clean"
}

/** Codes of the checks here that are about the local run only: none locks Deploy (the worker's `check::RUN_ONLY`). */
export const RUN_ONLY = new Set(['LOCAL_ENGINE_VERSION', 'LOCAL_VARIABLE_UNSET', 'UNCOMMITTED_CHANGES'])
/**
 * A problem that locks Deploy, by the check alone: a warning and what only the local run lacks don't. One the person
 * skipped does while it is still a block (a secret iii cloud needs a value for): the worker turns the others to info.
 */
export const locksDeploy = (p: Problem) =>
  p.severity === 'block' && !(p.source === 'check_here' && RUN_ONLY.has(p.code))

/**
 * The names this machine has no value for, which hold the local run (the worker's own gate: the ones the page hides,
 * such as a database's, included): the `names`, `what` it waits for, and `why` as a sentence. Null when none holds it.
 */
export function runWaits(c: Check): { names: string[]; what: string; why: string } | null {
  const unset = c.problems.filter(
    (p) => p.code === 'LOCAL_VARIABLE_UNSET' && p.owner === 'person' && p.severity === 'block' && !p.skipped,
  )
  if (!unset.length) return null
  const names = unset.map((p) => p.variable ?? variableName(p)).filter((n): n is string => !!n)
  const many = unset.length > 1
  const what = many ? `${unset.length} values` : (names[0] ?? 'a value')
  return {
    names,
    what,
    why: `the local run waits for ${what}${many ? " this machine doesn't have" : ', which has no value on this machine'}`,
  }
}

/** What only the person can fix or decide before a deploy. */
export const peopleToDecide = (c: Check) => c.problems.filter((p) => p.owner === 'person' && locksDeploy(p)).length

export function runLine(r: Run): string {
  if (r.status === 'failed') return `Local run failed${r.error ? ` at ${stageLabel(r.error.stage)}` : ''}`
  const hc = r.healthcheck?.status
  return `Local run: ${r.workers.ready} of ${r.workers.total} workers, ${r.routes.count} routes${hc != null ? `, healthcheck ${hc}` : ''}`
}

const RUN_LABELS: Record<Stage['name'], string> = {
  install: 'Frozen install',
  build: 'Build the workers',
  release: 'Release command',
  compose_up: 'Compose up',
  workers: 'Workers registered their functions',
  routes: 'Routes',
  healthcheck: 'Healthcheck',
}
export const stageLabel = (name: Stage['name']) => RUN_LABELS[name] ?? name

/**
 * What of the code failed in the local run that iii cloud does the same way, so it should fail there too. Only the
 * build and the workers' start: anything else that stops a run may be this machine's.
 */
export const failsThereToo = (code: string | undefined): { what: string; why: string } | null =>
  code === 'BUILD_FAILED'
    ? { what: 'the build failed here', why: 'iii cloud runs the same build, so it should fail there too' }
    : code === 'WORKERS_NOT_READY'
      ? { what: "a worker didn't start here", why: 'iii cloud starts the same code, so it should fail there too' }
      : null

/** The right-hand cell of a run stage: counts for workers and routes, the status for the healthcheck, else the time. */
export function stageTime(r: Run, s: Stage): string {
  if (s.status === 'pending' || s.status === 'skipped') return s.status === 'skipped' ? 'skipped' : ''
  if (s.status === 'running') return 'live'
  if (s.name === 'workers') return `${r.workers.ready} of ${r.workers.total}`
  if (s.name === 'routes') return String(r.routes.count)
  if (s.name === 'healthcheck' && r.healthcheck?.status != null) return String(r.healthcheck.status)
  return duration(s.duration_ms)
}

/** The local run's rows as the canvas words them: what the stage proves, not the command it runs. */
const RUN_ROWS: Record<Stage['name'], string> = {
  install: 'Install exactly what the lock file says',
  build: 'Build the workers',
  release: 'Database, with the rights iii cloud gives your app',
  compose_up: 'Start the workers',
  workers: 'Workers register their functions',
  routes: 'Every route answers',
  healthcheck: 'Health answers',
}

/** A row of the local run: the canvas's words; the command only under a stage that failed, where it says what broke. */
export function stageText(r: Run, s: Stage, postgres = false): { label: string; mono: string | null; note?: string } {
  const mono =
    s.name === 'routes'
      ? r.routes.prefix
      : s.name === 'healthcheck'
        ? r.healthcheck?.path
          ? `GET ${r.healthcheck.path}`
          : null
        : s.name === 'compose_up'
          ? null
          : s.detail
  return {
    label: RUN_ROWS[s.name] ?? stageLabel(s.name),
    mono: s.status === 'failed' ? mono : null,
    note: s.name === 'release' && postgres ? 'Local Postgres with pgvector, for this run only' : undefined,
  }
}

const CLOUD_LABELS: Record<string, string> = {
  validation: 'Validation',
  build: 'Build',
  resources: 'Resources',
  config_secrets: 'Config and secrets',
  workers: 'Workers',
  routes_tls: 'Routes and healthcheck',
}
export function cloudStageLabel(name: string): string {
  return CLOUD_LABELS[name] ?? name
}

const PLAIN: Record<string, string> = {
  CHAT_UNSUPPORTED: "This machine can't show your agent's chat here. Update the worker that runs your agent.",
  FOLDER_MISSING: 'The folder is no longer there: put it back, or remove the project from this list.',
  WORKTREE_FAILED: 'A separate copy of your code could not be prepared. Nothing was changed in your own files.',
  RUN_WAITS_FOR_VALUES: 'The local run starts once the value is saved.',
  RUN_BUSY: 'A local run is going. Stop it, or wait for it to end.',
  RUN_CANCELLED: 'You stopped the local run.',
  NO_RUN: 'No local run is going.',
  DOCKER_MISSING: "Docker isn't installed on this machine. Install it, then run again.",
  DOCKER_NOT_RUNNING: "Docker isn't running on this machine. Start it, then run again.",
  DOCKER_PERMISSION:
    "This user isn't allowed to use Docker. Add it to the docker group (or fix the socket's permissions), then run again.",
  DOCKER_FAILED: 'Docker stopped the local run.',
  POSTGRES_NOT_READY: "The local database didn't start in time. Run again.",
  RUN_TIMEOUT_SETUP: 'The run ran out of time while installing or starting on this machine. Run it again.',
  ENGINE_VERSION_NOT_COMPARED: "The iii version here wasn't compared with iii cloud's. Check again in a moment.",
  IDEMPOTENCY_KEY_REUSED: 'That request was already sent with different content. Try again.',
  WORKER_RESTARTED: 'A restart stopped this while it was running. Run it again.',
  DEVICE_CODE_EXPIRED: 'The sign-in code expired before it was approved. Start the sign-in again.',
  ACCOUNT_BLOCKED: 'This iii cloud account is blocked. Contact your team admin.',
  BROWSER_SIGN_IN_UNAVAILABLE: "Browser sign-in isn't available on this iii cloud yet",
  KEY_SIGN_IN_UNAVAILABLE: "This iii cloud can't sign in with an API key yet. Sign in with the browser instead.",
  NOT_SAVED:
    "Not saved: this API key can't write variables and the .env is tracked by git. Set it on iii cloud's website.",
  RUN_PANIC: 'The run stopped unexpectedly. Run it again.',
  PR_HEAD_CHANGED: 'The pull request changed after the check. Check again.',
  PR_NOT_MERGEABLE: "The pull request can't be merged yet. Open it on GitHub to see why, then check again.",
  MAIN_MOVED: 'The base branch moved after the check. Check again before you deploy.',
  PLAN_CHANGED: 'The plan changed after the check. Check again before you deploy.',
  SOURCE_CHANGED: 'The source or the compose file changed after the check. Check again before you deploy.',
  VALUES_CHANGED: 'Values were saved after the check, and iii cloud reads them. Check again before you deploy.',
  NOT_READY: 'The check no longer holds for this deploy. Check again before you deploy.',
  MERGE_CONFLICT: "Your commits conflict with the environment's branch, so they can't come in without resolving them.",
  MERGE_IN_PROGRESS:
    "A merge is still open in your agent's copy of the code: nothing new comes in until it is finished.",
  GIT_IDENTITY_MISSING:
    'Git here has no name and email, and the separate copy needs a merge commit. Set them with git config --global user.name "Your Name" and git config --global user.email you@example.com, then retry.',
  WORKTREE_PATH_TAKEN: 'The folder for the separate copy of your code is already used by something else.',
  NO_ACCESS: "You don't have access to that in iii cloud.",
  PUSH_REFUSED: 'GitHub refused the push.',
  PUSH_UNKNOWN: "Couldn't tell whether the push reached GitHub.",
  OWN_BRANCH_TAKEN: "GitHub already has a branch of the environment's own name with other commits. Nothing changed.",
  BRANCH_NOT_MOVED: 'The environment could not move to its own branch. Nothing was deployed. Deploy again to retry.',
  CLOUD_ERROR: 'iii cloud had a problem. Try again in a moment.',
  TIMEOUT: 'This is taking longer than expected. Wait a moment, then try again.',
  PROJECT_DELETED: 'That project no longer exists in iii cloud.',
  ENVIRONMENT_DELETED: 'That environment no longer exists in iii cloud.',
  NO_COMMITS: 'Commit something first: this folder has no commits yet, so there is nothing to put in iii cloud.',
  NEEDS_BROWSER_SIGN_IN: "This needs the browser sign-in: an API key can't do it. Sign in with the browser.",
  SIGN_IN_REQUIRED: 'You need to sign in to iii cloud again.',
  ENV_NAME_TAKEN: 'An environment with that name already exists in this project. Pick another name.',
  PROJECT_NAME_TAKEN: 'A project with that name already exists in this team. Pick another name.',
  BRANCH_NOT_FOUND: "That branch isn't on GitHub yet. Push it first, or pick another branch.",
  MANIFEST_NOT_FOUND: "That compose file isn't in the repository on that branch.",
  TEAM_FORBIDDEN: 'Only an owner or admin of the team can create this.',
  PLAN_LIMIT: 'The team plan has no room for another one. Remove one or change the plan.',
  NOT_CONNECTED: 'You are not signed in to iii cloud. Sign in again.',
  KEY_REJECTED: 'iii cloud rejected the API key. Check the key and try again.',
  NOT_FOUND: "iii cloud can't find that: it may have been deleted, or you can't see it.",
  ENVIRONMENT_CHANGED: 'Another environment is selected now. Nothing was changed: look at it again.',
  ROLE_REQUIRED: "Changing this environment's values takes Owner or Admin. Nothing was saved.",
  INVALID_REQUEST: "That request can't be taken.",
  NO_PROJECT: 'No project is open here yet. Open one from Home, or add one.',
  NO_ENVIRONMENT: 'This project has no environment yet. Add one first.',
  NO_GITHUB_REMOTE: "This folder isn't connected to a GitHub repository. Set GitHub as its origin, then try again.",
  DEPLOY_BUSY: 'A deployment is already going on in this environment. Wait for it to finish, then try again.',
  GH_NOT_LOGGED_IN: "GitHub isn't signed in on this machine.",
  PROJECT_EXISTS: 'This repository already has a project in that team. Open that one instead.',
  CLOUD_UNREACHABLE: "Couldn't reach iii cloud from this machine. Check your connection.",
  VAULT_UNAVAILABLE: "This machine's secret store didn't answer. Try again in a moment.",
  invocation_stopped: 'The iii cloud worker restarted while this ran. Look at this page before you try again.',
  TOOL_MISSING: "A program this run needs isn't installed. Install it, then run again.",
  ENGINE_CALL_FAILED: "Your agent's chat didn't answer. Try again, or open the full chat.",
  // Written for the agent: the person reads these only when a call of theirs reaches one.
  PERSON_ONLY: 'Changes to iii cloud are made on this page, not by your agent.',
  SECRET_VIA_API: 'Secret values are typed on this page, not sent by your agent.',
  NOT_AUTOMATIC: 'Your agent only does this when you ask it to do it all for you on this page.',
  HANDOFF_ENDED: 'That hand-off to your agent has ended. Start a new one on this page.',
  PRODUCTION_IS_THE_PERSONS: 'Production is deployed from this page, by you.',
  NOT_TEST_MODE: 'Your agent only fills names when you chose to just test the deploy. Add the rest on this page.',
  NOT_READ_BY_FILE: "The compose file doesn't read that name, so it can't be set.",
  NOT_FILLED: "That name couldn't be filled in. Set it on this page.",
  NOT_A_SECRET: "That isn't a name a secret can have.",
  DATABASE_FROM_CLOUD: 'iii cloud makes the database itself, so there is no database URL to give.',
  BOUND_BY_CLOUD: 'iii cloud sets that name at each deploy, so there is nothing to give.',
  NOT_IMPORTED: 'This project is not in iii cloud yet. Add it first.',
  CHECK_FIRST: 'Check the environment first.',
  MODE_REQUIRED: 'Choose how far to go (test or production) on this page.',
  NO_AGENT: 'No agent has a chat for this environment.',
  NOT_SENT: "Your agent's chat didn't take the message. Try again, or open the full chat.",
  NOT_OPEN: 'Your agent is not waiting for that answer any more.',
  NOT_AUTHORIZED: 'You asked a question, so your agent changes nothing. Let it fix, or continue the fix, to go on.',
  WRONG_CHAT: 'This chat is for another environment now. Look at the page again before you send.',
  ALREADY_BOUND: 'This hand-off already has its chat.',
}
const PLAIN_DETAIL: Record<string, string> = {
  WORKTREE_PATH_TAKEN: 'Remove or rename that folder, then try again.',
  GH_NOT_LOGGED_IN: 'Run gh auth login in a terminal, then try again.',
  BROWSER_SIGN_IN_UNAVAILABLE: 'Use an API key below. Browser sign-in arrives with the next iii cloud release.',
  MERGE_IN_PROGRESS:
    'Once a check has run, your agent can finish it in its copy. Until then, finish it in the same copy yourself, then check again. Nothing was checked.',
  MERGE_CONFLICT:
    'Once a check has run, your agent can merge them in its copy and resolve the conflicts. Until then, merge them in your folder yourself, then check again. Nothing was checked.',
  PUSH_REFUSED: 'Nothing was deployed. Check that you can push to this repository, then try again.',
  PUSH_UNKNOWN: 'See Deployments before you deploy again.',
}
const GENERIC = 'Something went wrong. Try again in a moment.'
const DROPPED =
  "The connection to this machine's iii cloud worker dropped. It may have finished: look before you try again."
/** A timeout or a lost connection: the worker may have done it already, so it is not a refusal. */
const TRANSPORT = /timeout|timed out|abort|network|connection|closed|disconnect/i
export const isTransportError = (e: { code?: string; message?: string }) => TRANSPORT.test(`${e.code} ${e.message}`)
/** Codes whose worker message is already the plain sentence ("billing no longer exists in iii cloud."). */
const OWN_WORDS = new Set([
  'RUN_BUSY',
  'DOCKER_FAILED',
  'PROJECT_DELETED',
  'CHAT_CANT_ACT',
  'CONFIRM_AGAIN',
  'MERGE_IN_PROGRESS',
  'NO_ACCESS',
  'OWN_BRANCH_TAKEN',
  'BRANCH_NOT_MOVED',
  'INVALID_REQUEST',
  'PROJECT_EXISTS',
  'NO_GITHUB_REMOTE',
  'FOLDER_MISSING',
  'GIVEN_ELSEWHERE',
])
/**
 * `values::save`, per value: what happened to it, after "Not saved." (`LOCAL_NOT_SAVED` comes with a saved one:
 * iii cloud has it, the run here's .env does not). `{env}`, `{name}` and `{file}` are the row's.
 */
const VALUE_PLAIN: Record<string, string> = {
  NOT_TRIED: 'The save stopped before this one.',
  ALREADY_SET: "It's already set in {env}; a copy never replaces a value.",
  FILE_CHANGED: '{file} no longer has {name}. Pick another source, or add it back to the file.',
  NO_URL: '{env} has no address yet.',
  NOT_SAVED: "iii cloud didn't take it.",
  LOCAL_NOT_SAVED:
    "Saved in iii cloud. The .env of the local run couldn't be written, so the local run doesn't have it.",
}
/** One value's result in words. The worker's NOT_SAVED ("iii cloud refused it (CODE).") is kept: it is its own. */
export function valueMessage(e: { code: string; message: string }, row: { env: string; name: string; file?: string }) {
  // The worker words these for the person: iii cloud's own sentence, or why the value was not sent.
  if ((e.code === 'NOT_SAVED' || e.code === 'NOT_TRIED') && e.message.trim()) return e.message
  const t = VALUE_PLAIN[e.code]
  if (!t) return plainMessage(e)
  return t
    .replace('{env}', row.env)
    .replace('{name}', row.name)
    .replace('{file}', row.file ?? 'The file')
}
/** The engine's "Function harness::projects::list not found in namespace default": the worker that lacks it, in words. */
export const missingWorker = (message: string) => {
  // The engine's own sentence only: anything else that mentions a function is not this.
  const ns = message.match(/^\s*Function\s+([\w-]+)(?:::[\w:-]+)?\s+not found in namespace\b/i)?.[1]
  return ns ? `This needs the ${ns} worker. Add it to this project and reload.` : null
}
/**
 * Text that was written for an agent, or that names something internal: a backtick, `::`, "harness", "the person",
 * a worktree, and (unless `names`) an UPPER_CASE code. Person-facing words never contain it.
 */
export const agentSpeak = (t: string, names = false) =>
  /`|::|harness|\bthe person\b|\bworktrees?\b/i.test(t) || (!names && /\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b/.test(t))
/** A plain sentence for people: known codes are worded here; raw tool output never reaches the page. */
export const plainMessage = (e: { code: string; message: string; status?: number }) => {
  const missing = missingWorker(e.message)
  if (missing) return missing
  const m = e.message
    .replace(new RegExp(`^(?:${e.code}|[A-Z][A-Z0-9_]{3,}):\\s*`), '')
    .replace(/\s*\(os error \d+\)/g, '')
  const raw = /\n|stderr|\bgh:|\bfatal:|\bexit (?:status|code)\b|^\s*at\s/i.test(m) || m.length > 200 || !m.trim()
  // iii cloud's own sentence for a refusal (4xx) is what the person should read: without its "(CODE)" tail.
  if (e.code === 'CLOUD_ERROR' && e.status && e.status >= 400 && e.status < 500 && !raw) {
    const own = m.replace(/\s*\((?:[A-Z][A-Z0-9_]+|HTTP \d+)\)\s*$/, '').trim()
    if (own && !agentSpeak(own, true)) return own
  }
  if (e.code === 'WORKTREE_PATH_TAKEN') {
    const path = m.match(/^(\S.*?) exists and is not\b/)?.[1]
    if (path && !agentSpeak(path, true)) return `${PLAIN.WORKTREE_PATH_TAKEN.replace(/\.$/, '')}: ${path}`
  }
  if (PLAIN[e.code] && (raw || !OWN_WORDS.has(e.code) || agentSpeak(m))) return PLAIN[e.code]
  // A dropped socket or a timeout with no worker code: the call may have gone through. A worker or iii cloud code
  // (RUN_TIMEOUT, CONFLICT) is a real answer, never a dropped connection.
  const coded = /^[A-Z][A-Z0-9_]+$/.test(e.code) && !/^(?:ERROR|TIMEOUT)$/.test(e.code)
  if (!e.status && !coded && (TRANSPORT.test(e.code) || isTransportError({ message: m }))) return DROPPED
  // iii cloud failing on its side (500, 502, 503) without a code of its own here: its words are not for the person.
  if (e.status && e.status >= 500 && !PLAIN[e.code]) return PLAIN.CLOUD_ERROR
  // A raw git or gh failure: its first useful line, never git's whole stderr.
  const out = !raw ? m : /^(?:GIT|GH)_FAILED$/.test(e.code) ? (firstLine(m) ?? GENERIC) : GENERIC
  // iii cloud's own sentence (it carries a status) may name a variable: only backticks and `::` are the agent's there.
  const named = out.replace(/(?:\s*\((?:[A-Z][A-Z0-9_]+|HTTP \d+)\))+\s*$/, '').trim()
  return agentSpeak(named, !!e.status) || !named ? GENERIC : named
}
/** A message's first line (cut at 200), unless it is empty or tool plumbing. */
const firstLine = (m: string) => {
  const first = m.split('\n')[0].trim()
  return !first || /stderr|\bexit (?:status|code)\b/i.test(first)
    ? null
    : first.length > 200
      ? `${first.slice(0, 199)}…`
      : first
}
/** A run error in words: the page's own for its code, else the message's first line (cut), never "Something went wrong" for a long one. */
export const runWords = (e: { code: string; message: string }) => {
  const w = plainMessage(e)
  if (w !== GENERIC) return w
  // The run's own first line ("npm ci in workers/api exited 1."), without the agent's backticks; never the agent's words.
  const line = firstLine(e.message.replace(new RegExp(`^(?:${e.code}|[A-Z][A-Z0-9_]{3,}):\\s*`), ''))?.replace(/`/g, '')
  return line && !agentSpeak(line, true) && !line.includes(e.code) ? line : w
}
/** The files a `MERGE_CONFLICT` lists at the end of its message. */
export const conflictFiles = (message: string) => message.match(/Conflicting files: (.+?)\.?$/)?.[1].split(', ') ?? []
/** The faint line under a headline: a known explanation. The worker's `fix` is for the agent, never shown. */
export const plainDetail = (e: { code: string }) => PLAIN_DETAIL[e.code]

/**
 * What the person reads under "How to fix it" for a problem code. `Problem.fix` is the agent's table
 * (skills/plan-codes.md) and is worded for it, so this map is the one owner of the person's words. A code
 * that is not here falls back to `fixWords`' cleaning of the agent's text, never to the raw text.
 */
const PERSON_FIX: Record<string, string> = {
  MANIFEST_NOT_FOUND:
    "The compose file isn't in your code at this commit. Add it, or pick another file in the environment's settings.",
  RUNTIME_UNSUPPORTED: "iii cloud can't build this worker's runtime. Port the worker, or run it somewhere else.",
  UNGROUPED_WORKER: 'Choose which group this worker joins, then check again.',
  UNKNOWN_GROUP_WORKER: "A group names a worker the compose file doesn't have. Fix the name, or remove the group.",
  CRON_GROUP_SCALED: "A group with a scheduled worker must run once. Set its scale to 1 in the environment's settings.",
  MULTIPLE_HTTP_GROUPS: 'iii cloud allows one group to serve http. Move the other http worker into it, or remove it.',
  INVALID_BRANCH: "The environment's branch name isn't valid. Set an existing branch in the environment's settings.",
  INVALID_RELEASE_WORKER: "The release step names a worker that isn't in the file. Name one that is.",
  WEB_CONTAINER_UNKNOWN: "The web setting names a container that isn't in the file. Name one that is.",
  WEB_CONTAINER_OUTSIDE_HTTP_GROUP: 'Put the web container in the http group, in the group settings.',
  WEB_PORT_RESERVED: 'iii cloud reserves that web port. Choose another one.',
  WEB_CONSOLE_PUBLIC: 'The console must not be public. Set its access to team only.',
  WEB_API_WITHOUT_HTTP: 'The web API prefix has no http worker behind it. Add the http worker, or remove the prefix.',
  WEB_DIRECTORY_UNKNOWN: 'Set the web directory to the folder that holds the site, the one with its package.json.',
  UNKNOWN_SCALE_QUEUE: "A scale rule names a queue the file doesn't have. Fix the queue name in the rule.",
  INVALID_RESOURCE_REQUEST: "Fix the resource's kind, alias or mode in the compose file.",
  ROUTE_OUTSIDE_HTTP_GROUP:
    'A route is served by a worker outside the http group. Move it into the group, or stop it serving routes.',
  LIMIT_EXCEEDED: "A plan limit is reached. Ask for less in the file, or change the plan on iii cloud's website.",
  QUEUE_TOPOLOGY_IMMUTABLE:
    'Restore the queue names and settings the environment already has. A new layout needs a new environment.',
  LITERAL_CREDENTIAL:
    'A credential is written in the file. Rotate it if it was real, and set its value on this page instead.',
  SECRET_MISSING: 'This page asks for the value. Set it under Secrets & variables.',
  EMPTY_DEFAULT_VARIABLE: 'This is a value you set on this page. Set it under Secrets & variables.',
  LOCAL_VARIABLE_UNSET:
    "iii cloud has a value, but the run on this machine doesn't. Add it to an env file in your folder, or skip it to run it empty.",
  LOCAL_CONFIG_NOT_SET:
    "A worker setting has no value in iii cloud. Set it in the compose file's config, or on iii cloud's website.",
  ENV_FILE_MISSING:
    "The file refers to an .env that your repository doesn't have. Move the values into the compose file's variables, then set them on this page.",
  ENV_FILE_SHADOWED: "The environment's variables replace the values in the .env file. Nothing to do.",
  PRE_RUN_REPLICATED: 'A pre-run step runs on every replica. Move it to the release step if it must run once.',
  CUSTOM_REGISTRY_PACKAGE: 'This package comes from a custom registry. Nothing to do.',
  SQLITE_DEFAULT_REPLACED: 'iii cloud uses Postgres instead of the SQLite default. Nothing to do.',
  STORAGE_DEFAULT_REPLACED: 'iii cloud replaces the local storage default. Nothing to do.',
  QUEUE_SEMANTICS_CHANGED: 'Queues behave differently in iii cloud. Read the note above. Nothing to do.',
  DATABASE_NOT_MANAGED:
    "iii cloud makes the database itself. Point the app at the database iii cloud makes, and don't set a database URL by hand.",
  GH_NOT_LOGGED_IN: 'Run gh auth login in a terminal, then check again.',
  SIGN_IN_REQUIRED: 'Sign in to iii cloud, then check again.',
  PROJECT_DELETED: 'This project was removed in iii cloud. Choose another one.',
  ENVIRONMENT_DELETED: 'This environment was removed in iii cloud. Choose another one.',
  REPOSITORY_MISMATCH:
    "This project deploys another repository. Open that repository's folder, or pick a project of this one.",
  TOOL_MISSING:
    "A program this run needs isn't installed. Install it, or set the iii binary in this worker's settings, then run again.",
  DOCKER_MISSING: "Docker isn't installed. Install it, then run again.",
  DOCKER_NOT_RUNNING: "Docker is installed but isn't running. Start it, then run again.",
  DOCKER_PERMISSION: "This user can't use Docker. Add it to the docker group, then run again.",
  DOCKER_FAILED: 'Docker stopped the run. Read what it printed below, then run again.',
  POSTGRES_NOT_READY: "The local database didn't start in time. Run again.",
  PORT_IN_USE: 'A port the local database needs is taken on this machine. Run again.',
  RUN_TIMEOUT_SETUP: 'The first install or image pull is slow on this machine. Run again.',
  RUN_CANCELLED: "You stopped the local run. Run it again when you're ready.",
  WORKER_RESTARTED: 'The iii cloud worker restarted during the run, so it counted as failed. Run again.',
  RUN_PANIC: 'The run stopped unexpectedly. Run it again.',
  ENGINE_VERSION_NOT_COMPARED:
    "iii cloud's engine version couldn't be read, so it wasn't compared with yours. Nothing to do.",
}

/** The faint "iii <cloud version>" the engine-mismatch row names, for the sentence that tells what to install. */
const localEngineFix = (title: string) =>
  title.includes(' here, the cloud runs ')
    ? 'Run `iii update` in a terminal, then check again.'
    : "Install iii, or set where it is in this worker's settings (iii binary), then check again."

const AGENT_SENTENCE =
  /^(?:verify|never|do not|don't|note only|info only|stage)\b|\byou(?:'ll|'re)?\b|\bthe person\b|\btool input\b|\bcall's input\b|::|harness|\bworktrees?\b|\b(?:log_tail|context\.\w+|run\.\w+|status\.\w+)/i
/** An UPPER_CASE word that is not a variable's name is a code (`MISSING_WORKER_DIRECTORY`): no person's word. */
const CODE_WORD = /\b(?!\w*_(?:URL|KEY|SECRET|TOKEN|ID|NAME|PASSWORD|HOST|PORT)\b)[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b/
/** A fix's sentences that a person can read: the agent's instructions, checks and warnings are dropped. */
const cleanFix = (fix: string) =>
  fix
    .split(/(?<=[.!?])\s+/)
    .map((x) => x.trim().replace(/^(?:Edit|Person decides)(?: [^:.`]*)?:\s*/i, ''))
    .filter((x) => x && !AGENT_SENTENCE.test(x) && !CODE_WORD.test(x))
    .map((x) => x[0].toUpperCase() + x.slice(1))
    .join(' ')

/** A fix that is only a note: nothing to ask the agent to do. */
export const noteOnlyFix = (fix: string | null | undefined) =>
  !!fix && /^(?:note only|info only)\b|\bno fix needed\b|\bnothing to (?:fix|do|edit)\b/i.test(fix.trim())

/**
 * The words under "How to fix it". `who` is whose the row is: a person's row shows the person's own sentence, an
 * agent's row shows what the agent will do (its instructions to itself, and "tell the person", removed). Null: say nothing.
 */
export function fixWords(
  code: string | null,
  fix: string | null | undefined,
  owner: 'agent' | 'person' | 'none',
  title = '',
): string | null {
  // With an iii newer than iii cloud's the worker sends no fix: nothing to do.
  if (code === 'LOCAL_ENGINE_VERSION') return fix ? localEngineFix(title) : null
  if (owner !== 'agent' && code && PERSON_FIX[code]) return PERSON_FIX[code]
  if (!fix) return null
  const own = fix.trim().replace(/^in the worktree,\s*(\S)/i, (_, ch: string) => ch.toUpperCase())
  const clean = cleanFix(own)
  return clean || null
}

/** Problem ids the agent is working on, only while it works. */
export const workingOnIds = (s: Status): Set<string> =>
  new Set(s.agent?.state === 'working' ? (s.agent.working_on ?? []) : [])

/** The cloud part of the check did not run (the commit is not pushed, or this cloud does not plan it). */
export const cloudPending = (c: Check) =>
  c.plan.status === 'not_pushed' || c.plan.status === 'commit_not_planned' || c.plan.status === 'unavailable'

/**
 * The worktree's fix branch, which `check {push: true}` pushes first: an `iii-cloud/` branch no environment
 * deploys (the worker refuses any other). Null in the checkout, or on a branch an environment deploys.
 */
export function fixBranch(s: Status): string | null {
  const p = s.project
  const w = p?.workspace
  if (w?.mode !== 'worktree' || !w.branch.startsWith('iii-cloud/')) return null
  const envs = [...(p?.environments ?? []), ...(p?.cloud_projects ?? []).flatMap((x) => x.environments ?? [])]
  return envs.some((e) => e.branch === w.branch) ? null : w.branch
}

export function cloudPendingNote(s: Status): string | null {
  const c = s.check
  if (!c) return null
  const notOnGitHub = c.plan.status === 'not_pushed' || c.plan.status === 'commit_not_planned'
  // No open hand-off: no agent pushes it; the page's Check again does (CheckStage sends `push` with a fix branch).
  if (notOnGitHub && !(s.agent && !['done', 'stopped'].includes(s.agent.state))) {
    const b = fixBranch(s)
    return `iii cloud checks a commit once it is on GitHub${b ? `: Check again pushes ${b} first.` : '.'}`
  }
  if (c.plan.status === 'not_pushed') {
    return "iii cloud hasn't checked this commit yet: your agent pushes the branch, then checks again."
  }
  if (c.plan.status === 'commit_not_planned') {
    return "iii cloud can't see this commit in the repository yet. Your agent pushes the branch, then checks again."
  }
  if (c.plan.status === 'unavailable') return "iii cloud couldn't check this commit just now. Check again in a moment."
  return null
}

/** The agent is already on this kind of hand-off: starting another would start a second session. */
export function activeSameKind(s: Status, kind: HandoffKind): boolean {
  const a = s.agent
  if (!a || !['starting', 'working', 'waiting_for_you', 'waiting'].includes(a.state)) return false
  return (a.kind ?? s.handoff_brief?.kind ?? 'ready') === kind
}

/** The items the agent was asked to fix (`Problem.id`s, `local_run`): [] is all of them. */
export const askedFor = (s: Status): string[] => s.agent?.problem_ids ?? s.handoff_brief?.problem_ids ?? []

/** The items the active ready hand-off covers: null when none is active, [] when it covers all. */
export function agentScope(s: Status): string[] | null {
  const a = s.agent
  if (!a || !['starting', 'working', 'waiting_for_you', 'waiting', 'stalled', 'done'].includes(a.state)) return null
  if ((a.kind ?? s.handoff_brief?.kind ?? 'ready') !== 'ready') return null
  return askedFor(s)
}

/** An active ready hand-off covers this item (`Problem.id` or `local_run`). */
export function inAgentScope(s: Status, id: string): boolean {
  const scope = agentScope(s)
  return scope !== null && (scope.length === 0 || scope.includes(id))
}

/** The commit of the deploy on its way to `envId`: pressed here or elsewhere, with no deployment yet. */
export const sendingTo = (
  s: Pick<Status, 'project' | 'sending' | 'sending_deploys'>,
  envId: string | null | undefined,
): string | null =>
  (s.project?.environment?.id === envId
    ? s.sending
    : s.sending_deploys?.find((d) => d.environment_id === envId)?.commit) ?? null

/** The deploy-fix agent is on this deployment (an older worker's brief names none: then it is). */
export const fixingThis = (s: Status, d: Deploy) =>
  activeSameKind(s, 'deploy_fix') && (s.handoff_brief?.deploy?.id ?? d.id) === d.id

/** The pull request that counts: a merged one, or an open one for the commit that was checked. A closed one is no pull request. */
export function usablePr(s: Status): Status['pr'] {
  const p = s.pr
  if (!p) return null
  if (p.state === 'MERGED') return p
  return p.state === 'OPEN' && s.check && p.head_sha === s.check.commit ? p : null
}

/**
 * The pull request this hand-off made: on its workspace's branch, and (once merged) not the commit the hand-off
 * started from: an earlier pull request from the same branch, merged before the agent began, is not its work.
 * The status carries no creation time, so the starting commit is what tells them apart.
 */
export function handoffPr(s: Status): Status['pr'] {
  const p = usablePr(s)
  const branch = s.handoff_brief?.worktree?.branch ?? s.project?.workspace?.branch
  if (!p || !branch || p.head !== branch) return null
  return p.state === 'MERGED' && p.head_sha === s.handoff_brief?.commit ? null : p
}

/**
 * What the agent's finished work deployed: a deployment of this environment (not production) that this worker made
 * after the hand-off began. Null when it made none.
 */
export function handoffDeploy(s: Status): Deploy | null {
  const a = s.agent
  const env = s.project?.environment
  if (!a || !env || env.production) return null
  const since = Date.parse(a.started_at)
  return s.deploys.find((d) => d.environment_id === env.id && !!d.check_id && Date.parse(d.created_at) >= since) ?? null
}

/** A merged pull request whose deployment is already live: there is nothing new to deploy from it. */
export function mergedAndLive(s: Status, serving?: { id: string; sha: string } | null): boolean {
  const p = usablePr(s)
  if (p?.state !== 'MERGED') return false
  // Only the deployment serving the environment now (`servingOf`): an older one keeps `ready` after it is replaced.
  const d = serving ?? servingDeploy(s)
  if (!d) return false
  const sha = 'sha' in d ? d.sha : d.commit.sha
  return s.deploys.find((x) => x.id === d.id)?.pr === p.number || sha === p.head_sha || sha === s.check?.commit
}

/** This check was deployed, by the worker or by its pull request merged on GitHub: it is no next step. */
export const wentUp = (s: Status, c: Check): boolean =>
  (!!c.went_up && !s.deploys.some((d) => d.check_id === c.id && d.outcome === 'canceled')) ||
  (s.pr?.state === 'MERGED' &&
    s.pr.head_sha === c.commit &&
    s.deploys.some((d) => d.environment_id === c.environment_id && Date.parse(d.created_at) > Date.parse(c.checked_at)))

/**
 * What came after a failed deployment: the first one that went live, or the one its fix goes out with now. `fix`: it
 * has this one's fix, by the worker's record. Null when it still has to be fixed. Rolling back fixes nothing.
 */
export function cameOf(s: Status, failed: Deploy): { deploy: Deploy; fix: boolean; live: boolean } | null {
  const later = s.deploys
    .filter((d) => d.environment_id === failed.environment_id && d.number > failed.number && d.type !== 'rollback')
    .sort((a, b) => a.number - b.number)
  const has = (d: Deploy) => !!d.fixes?.includes(failed.id)
  const live = later.find((d) => d.outcome === 'ready')
  if (live) return { deploy: live, fix: has(live), live: true }
  const out = later.find((d) => d.outcome === 'running' && has(d))
  return out ? { deploy: out, fix: true, live: false } : null
}

/** The repository's default branch, as the worker reports it. */
export const defaultBranch = (s: Status): string | null => s.project?.default_branch ?? null

/**
 * One set of sentence-case words for a deployment's state, the cloud console's (never lower-cased or
 * de-underscored on the fly). `ready` is the one serving (`Live`, see `deployState`); an older one is `Replaced`.
 */
export const OUTCOME_LABEL: Record<Deploy['outcome'], string> = {
  running: 'Deploying',
  ready: 'Live',
  failed: 'Failed',
  no_route: 'No route',
  canceled: 'Canceled',
  replaced: 'Replaced',
}
export const CONNECTION_LABEL: Record<Connection['status'], string> = {
  signed_out: 'Signed out',
  waiting: 'Waiting for you',
  connected: 'Signed in',
  expired: 'Expired',
  error: 'Error',
}
export const GONE_LABEL = 'Environment or deployment no longer exists'

export type Tone = RowTone | 'ghost'
type Stateful = { id: string; status: string; outcome?: Deploy['outcome']; current?: boolean }

/**
 * The word and dot of one deployment, the same on every screen (local record or iii cloud's list). `serving` is
 * the id of the one serving the environment (`servingId`): it is Live, and any other that went ready is Replaced.
 */
export function deployState(d: Stateful, serving: string | null = null): { label: string; tone: Tone } {
  if (d.status === 'gone') return { label: GONE_LABEL, tone: 'ghost' }
  if (d.current || d.id === serving) return { label: 'Live', tone: 'ok' }
  if (d.status === 'needs_action') return { label: 'Needs your action', tone: 'warn' }
  const o =
    d.outcome ?? (d.status === 'queued' || d.status === 'in_progress' ? 'running' : (d.status as Deploy['outcome']))
  const label = o === 'ready' ? OUTCOME_LABEL.replaced : (OUTCOME_LABEL[o] ?? o)
  return { label, tone: o === 'running' ? 'live' : o === 'failed' || o === 'no_route' ? 'alert' : 'ghost' }
}

/**
 * The id of the deployment serving an environment: iii cloud's `current` one. With the list read and no current row in
 * it (a rollback to a deployment beyond its first page) none is named; only without the list does the worker's own
 * newest ready one stand in.
 */
export const servingId = (s: Status, envId: string | undefined, cloud?: CloudDeployment[] | null): string | null =>
  cloud ? (cloud.find((d) => d.current)?.id ?? null) : (servingDeploy(s, envId)?.id ?? null)

/**
 * Whether iii cloud's list, read, may be hiding what serves the environment: it has a next page, or shows that
 * something was ready (a `ready` row; a `replaced` one never served: iii cloud replaces only a deployment that was
 * waiting for confirmation). Otherwise nothing is live: say so.
 */
export const listMayHideServing = (l: DeploymentList): boolean =>
  !!l.next_cursor || l.deployments.some((d) => d.status === 'ready')

/**
 * The deployment serving an environment, by iii cloud's list, for text that names it ("dev serves #5"). Until the
 * list is read it names none: the worker's own record can be out of date (a rollback made in the console).
 */
export function servingNamed(
  s: Status,
  envId: string | undefined,
  cloud: CloudDeployment[] | null | undefined,
): { number: number; sha: string } | null {
  if (!cloud) return null
  const id = servingId(s, envId, cloud)
  const c = cloud.find((d) => d.id === id)
  const l = s.deploys.find((d) => d.id === id)
  const number = c?.number ?? l?.number
  const sha = l?.commit.sha ?? c?.commit?.sha
  return id && number != null && sha ? { number, sha } : null
}

/**
 * The number serving an environment, for a failure's line ("production still serves #56"): by iii cloud's list (the
 * worker keeps only its latest records); null when the list says nothing is live; undefined until it is read, or
 * when its first page may hide it.
 */
export function servingNumberOf(
  s: Status,
  envId: string,
  list: DeploymentList | null | undefined,
): number | null | undefined {
  if (!list) return undefined
  const named = servingNamed(s, envId, list.deployments)
  return named ? named.number : listMayHideServing(list) ? undefined : null
}

/** The word of a local deployment record; pass `serving` to tell Live from Replaced. */
export const deployWord = (d: Deploy, serving: string | null = null) => deployState(d, serving).label

export type Live = { label: string; tone: Tone; sha: string | null }
/**
 * An environment's state from iii cloud's deployments (newest first); null before they are read. `nextCursor`: the
 * list's next page, if it has one (a first page of waiting deployments can hide what serves).
 */
export function liveOf(list: CloudDeployment[] | null | undefined, nextCursor?: string | null): Live | null {
  if (!list) return null
  const newest = list[0]
  const current = list.find((d) => d.current)
  if (newest && newest !== current && ['queued', 'in_progress', 'needs_action', 'failed'].includes(newest.status)) {
    const st = deployState(newest)
    return {
      label: newest.status === 'failed' ? 'Last deployment failed' : st.label,
      tone: st.tone,
      sha: newest.commit?.sha ?? null,
    }
  }
  if (current) return { label: 'Live', tone: 'ok', sha: current.commit?.sha ?? null }
  // No current row, but something may be live (a rollback to a deployment beyond the list's first page): the one rule
  // of `listMayHideServing`, so this and the footer cannot disagree; it is live, and the list can't say which.
  if (listMayHideServing({ deployments: list, next_cursor: nextCursor }))
    return { label: 'Live', tone: 'ok', sha: null }
  return { label: 'Nothing live yet', tone: 'ghost', sha: null }
}

/** 14:34 today, else 3 Dec. */
export function when(iso: string): string {
  return new Date(iso).toDateString() === new Date().toDateString() ? clock(iso) : shortDate(iso)
}

/** Who started a deployment, as iii cloud says: you, a teammate by name, an API key, or null for a push. */
function whoStarted(cloud: CloudDeployment | null | undefined, s: Status, members: Members | null | undefined) {
  const uid = cloud?.triggered_by.user_id
  if (uid) {
    if (uid === s.connection.user?.id) return 'you'
    const u = members?.members.find((m) => m.user.id === uid)?.user
    return u?.name ?? u?.github_login ?? u?.email ?? 'a teammate'
  }
  return cloud?.triggered_by.api_key_id ? 'an API key' : null
}

export type Origin = {
  /** Who started it, in words ("you", "bruno"); null when no one is named (a push). */
  by: string | null
  /** Where it came from. */
  from: 'machine' | 'push' | 'console' | 'merge'
  /** A ready check of the deployed commit existed. */
  checked: boolean
  /** The pull request that was merged, for `from: 'merge'`. */
  pr: number | null
  /** "you, from this machine", "a push to GitHub", "you, from the merge of #12 · approved by you". */
  origin: string
  /** `origin`, then ` · checked` or `, not checked`: "you, from this machine · checked". */
  line: string
}

/**
 * The one answer to "who started this deployment, from where, and was it checked first".
 * The worker's own record (`status.deploys`) wins for where and whether it was checked: only it knows what it
 * deployed (`check_id`), merged (`pr`, `approved_by_worker`) and checked (`checked_ready`). iii cloud's list wins
 * for who: its `triggered_by` is the actor. `from_console` is not "from the console": the worker also sets it
 * for a push (it did not create that deployment either), so a push is told by `type` before it.
 */
export function deployOrigin(
  s: Status,
  ref: { id: string; type?: string },
  cloud?: CloudDeployment | null,
  members?: Members | null,
): Origin {
  const local = s.deploys.find((d) => d.id === ref.id)
  const type = local?.type ?? cloud?.type ?? ref.type
  const pr = local?.pr ?? null
  // `check_id` is set only by the worker's own deploy; an approval it made, or a record it created, say the same.
  const machine =
    !!local && (!!local.check_id || local.approved_by_worker || (type === 'manual' && local.from_console === false))
  const named = whoStarted(cloud, s, members)
  // A rollback is the person's action on this page (nowhere else offers it): theirs reads "from this page" (any other deploy of this worker, "from this machine").
  const mine = type === 'rollback' && named === 'you'
  const from: Origin['from'] = pr != null ? 'merge' : machine || mine ? 'machine' : type === 'push' ? 'push' : 'console'
  // The worker deployed it with the person's credentials: an API key or no name from iii cloud is still "you".
  const by =
    from === 'machine' || (from === 'merge' && local?.approved_by_worker)
      ? named && named !== 'an API key'
        ? named
        : 'you'
      : named
  const what =
    from === 'merge'
      ? `the merge of #${pr}`
      : mine
        ? 'this page'
        : from === 'machine'
          ? 'this machine'
          : from === 'push'
            ? 'a push to GitHub'
            : from === 'console'
              ? "iii cloud's website"
              : ''
  const origin = from === 'push' ? (by ? `${what} by ${by}` : what) : `${by ? `${by}, ` : ''}from ${what}`
  const checked = !!local?.checked_ready
  return { by, from, checked, pr, origin, line: `${origin}${checked ? ' · checked' : ', not checked'}` }
}

/**
 * The pull request whose merge brought a deployment, when it takes another environment of the project into this one
 * (D-225). GitHub says the number in the commit ("Merge pull request #1 from ada/iii-cloud/test", "… (#1)"); which
 * environment, its branch there or the title `iii-cloud::promote` gave it (`Promote test to production: 12 commits`).
 */
export function promotedBy(s: Status, d: Deploy): { pr: string; from: string } | null {
  const envs = s.project?.environments ?? []
  const to = envs.find((e) => e.id === d.environment_id)
  const lines = (d.commit.message ?? '').split('\n')
  const merge = /^Merge pull request #(\d+) from [^/\s]+\/(\S+)/.exec(lines[0])
  const pr = merge?.[1] ?? /\(#(\d+)\)\s*$/.exec(lines[0])?.[1]
  if (!to || !pr) return null
  const titled = (name: string) => {
    const title = `Promote ${name} to ${to.name}`
    return lines.some((l) => l.startsWith(title) && /^(?:[:\s]|$)/.test(l.slice(title.length)))
  }
  const from = envs.find((e) => e.id !== to.id && (e.branch === merge?.[2] || titled(e.name)))
  return from ? { pr, from: from.name } : null
}

// Colour codes (with or without their escape character), and the lines that are only drawing.
export const ANSI = new RegExp(`${String.fromCharCode(27)}\\[[0-9;]*[A-Za-z]|\\[[0-9;]*m(?![\\w.-]*\\])`, 'g')
const DRAWING = /^[\s\-=_*#~.\u2500-\u257f]+$/
// Not the `[m` that starts a container's prefix (`[mcp-server]`).
const BARE_CODE = new RegExp(`(?<!${String.fromCharCode(27)})\\[[0-9;]*m(?![\\w.-]*\\])`, 'g')
/** An identifier that names a variable: upper case with an underscore (`JWT_SECRET`), not a node error code or an HTTP status (`ERR_*`, `HTTP_*`). */
const VARIABLE = /\b(?!ERR_|HTTP_)[A-Z][A-Z0-9]*_[A-Z0-9_]+\b/
const FAILURE = /invalid|missing|required|not set|error|refus|forbidden|denied|not allowed|fatal|panic/i

/** Each name as a whole word, any case: `port` is not in "report". */
const wholeWords = (names: string[]) =>
  names.filter(Boolean).map((n) => new RegExp(`\\b${n.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}\\b`, 'i'))

/** The containers a failure of the workers stage names (the worker's `… Did not connect: a, b.`). */
export const notConnected = (e: { message: string } | null | undefined): string[] =>
  /Did not connect: ([^.]+)\./.exec(e?.message ?? '')?.[1].split(', ') ?? []

/**
 * The run's last lines that say something, for a stop: no blanks or separators (`[worker] ` prefixes and colour codes
 * do not hide them), at most `max`, from the start of the last run of lines that name the failure.
 */
export function runTail(log: string[], max = 6, names: string[] = []): string[] {
  // A container that did not connect: its own lines (`[name] …`) say why, the compose file's progress lines do not.
  const own = log.filter((raw) => names.some((n) => raw.startsWith(`[${n}] `)))
  const kept = (own.length ? own : log)
    .map((raw) => ({
      raw: raw.replace(BARE_CODE, ''),
      plain: raw.replace(ANSI, '').replace(/^(?:\s*\[[^\]]*\])+\s*/, ''),
    }))
    .filter((l) => l.plain.trim() && !DRAWING.test(l.plain))
  if (kept.length <= max) return kept.map((l) => l.raw)
  // Anchor on the start of a run of failure lines before the final two (those are usually the exit lines): the last run
  // that names a variable (an identifier like `JWT_SECRET`, or one of `names`), else the last run. An earlier "missing
  // peer …" line, or the throw that follows the printed names, then does not take the message's place.
  const hit = (i: number) => FAILURE.test(kept[i].plain)
  const named = (i: number) => VARIABLE.test(kept[i].plain) || wholeWords(names).some((re) => re.test(kept[i].plain))
  const runs: { from: number; named: boolean }[] = []
  for (let i = 0; i <= kept.length - 3; i++) {
    if (!hit(i)) continue
    const last = runs.at(-1)
    if (last && runs.length && hit(i - 1)) last.named ||= named(i)
    else runs.push({ from: i, named: named(i) })
  }
  const pick = [...runs].reverse().find((r) => r.named) ?? runs.at(-1)
  if (!pick) return kept.slice(-max).map((l) => l.raw)
  const f = pick.from
  return kept.slice(f, f + max).map((l) => l.raw)
}

/** The call the agent waits on for the person's OK; null when it waits for nothing of the kind. */
export function heldCall(a: AgentRun | null | undefined): HeldCall | null {
  if (!a || a.state !== 'waiting_for_you' || a.question_source !== 'approval' || a.unreachable) return null
  return a.approval ?? null
}
/** "wants to delete testes/dist, with everything in it"; the function's name when the machine has no words for it. */
export const wantsTo = ({ words, function_id: fn, namespace: ns }: HeldCall) => {
  const what = words
    ? words.charAt(0).toLowerCase() + words.slice(1).replace(/\.$/, '')
    : fn && words === null
      ? `call ${fn}`
      : 'do something that needs your OK'
  return `wants to ${what}${ns ? `, in ${ns}` : ''}`
}

/** The call with which a fix sends its branch to GitHub. */
export const PUSH_ID = 'iii-cloud::handoff::push'

/** One line for each change of a sending: "Adds the comma · brindes.py · Not tested". */
export function sendLines(sends: Sends): string[] {
  const tested = ({ tested, with: how }: Sends['changes'][number]) => {
    if (tested === 'no') return 'Not tested'
    if (tested !== 'said') return null
    if (!how) return 'Tested, the agent says'
    return how === 'run' ? 'Tested when it runs here' : `Tested with ${how}, the agent says`
  }
  const lines = sends.changes.map((c) => {
    const what = c.what ?? (sends.changes.length > 1 ? 'Also changes, with no word of the agent' : null)
    return [what, c.files.map((f) => f.file).join(', '), tested(c)].filter(Boolean).join(' · ')
  })
  const more = sends.more_files ?? 0
  return more > 0 ? [...lines, `${more} more ${more === 1 ? 'file' : 'files'}`] : lines
}

/**
 * The agent really asks the person something: `waiting_for_you` with `question_source: "agent"`. A text the worker makes
 * from the check's open problems (`"check"`) is a note, not a question. Without the field: a text that does not start with
 * a problem code and a colon.
 */
export function agentAsks(s: Status): boolean {
  const a = s.agent
  if (!a || a.state !== 'waiting_for_you' || a.unreachable || chatDidntStart(s)) return false
  // The check screen's card shows only a hand-off for the check: no card, no count.
  if ((a.kind ?? s.handoff_brief?.kind ?? 'ready') === 'pull_request') return false
  if (a.question_source) return a.question_source === 'agent'
  return !/^[A-Z][A-Z0-9_]{2,}:/.test(a.question ?? '')
}

/**
 * The hand-off's chat never started: the worker ends it `stopped` with the reason in `note` (an older worker
 * said `waiting_for_you` or `stalled` with the same words in `question`). Nothing is asked of the person.
 */
export function chatDidntStart(s: Status): boolean {
  const a = s.agent
  if (!a) return false
  const text = a.note ?? a.question ?? ''
  return (
    ['stopped', 'waiting_for_you', 'stalled'].includes(a.state) && /chat (?:didn't|did not|never) start/i.test(text)
  )
}

/** The agent is actually working: `starting` or `working`. Not `waiting` (observing), `stalled` (no progress) or `waiting_for_you` (its question). */
export const agentWorking = (s: Status) =>
  !!s.agent && ['starting', 'working'].includes(s.agent.state) && !unsent(s.agent)

/** What the person does while the hand-off's message waits in the chat. */
export const UNSENT = 'Your agent starts when you send it. Choose its model there first if you want another one.'

/** The hand-off's message waits in a chat for the person to send it: the agent has not begun. */
export const unsent = (a: { state: string; draft?: boolean; session_id?: string | null } | null | undefined) =>
  !!a && a.state === 'starting' && !!a.draft && !a.session_id

const WORKER_OBSERVED_ENDS = new Set(['the run here to end', 'the check to end', 'the deploy to end'])
/** What the agent waits for, after "waits": " for the check to end" for the worker's own texts, else the agent's label quoted (cut at 80). */
export const waitsFor = (a: { waiting_for?: string | null }) => {
  const w = a.waiting_for?.trim()
  if (!w) return ''
  const cut = w.length > 80 ? `${w.slice(0, 79)}…` : w
  return WORKER_OBSERVED_ENDS.has(w) ? ` for ${w}` : `: "${cut}"`
}

/** The agent is mid-run on another kind of hand-off: a new request goes to it as a follow-up, not into a new chat. */
export function followUp(s: Status, kind: HandoffKind): boolean {
  const a = s.agent
  if (!a || !['starting', 'working'].includes(a.state)) return false
  return (a.kind ?? s.handoff_brief?.kind ?? 'ready') !== kind
}

/**
 * The message of another hand-off waits in its chat for the person to send it, and this request would reach nobody: the
 * worker takes it for that agent, which has not begun. A fix of a deployment, or of what is live, takes its place and
 * begins (`fix::join`).
 */
export const draftFirst = (s: Status, kind: HandoffKind): boolean =>
  followUp(s, kind) && unsent(s.agent) && kind !== 'deploy_fix' && kind !== 'live_fix'

/**
 * "Do it for me" is at work on this environment and the request goes into its chat: the worker starts no other agent
 * (`handoff::create`). Only the check's problems do: a fix of a deployment, or of what is live, waits for that agent
 * and then begins as its own (`fix::join`).
 */
const goesToAuto = (s: Status, kind: HandoffKind, envId: string | undefined): boolean => {
  const a = s.agent
  return (
    kind === 'ready' &&
    !!a &&
    (a.kind ?? s.handoff_brief?.kind) === 'auto' &&
    (a.environment_id ?? s.project?.environment?.id) === envId &&
    ['starting', 'working', 'waiting'].includes(a.state)
  )
}

/**
 * What the press of a fix of this environment lets it do, said beside the button (`PressNote`). Outside production no
 * pull request is opened; an environment that is not known counts as production, as in the worker (`leave.rs`). iii
 * cloud says the same beside "Fix on <machine>" (`reachWords`). What goes to the automatic agent is under that button's
 * words, not these (`autoAllows`): it deploys what is not production (`auto::deploy`). While a message waits to
 * be sent, the button only leads to it.
 */
export const pressAllows = (s: Status, kind: HandoffKind, envId = s.project?.environment?.id): string => {
  const p = s.project
  if (draftFirst(s, kind) && (s.agent?.environment_id ?? p?.environment?.id) === envId) return SEND_IT
  const env = p?.environments.find((e) => e.id === envId) ?? (p?.environment?.id === envId ? p?.environment : null)
  if (goesToAuto(s, kind, envId))
    return `This goes to the agent already working on ${env?.name ?? 'this environment'}. It pushes what it changes to a branch of its own without asking${env?.production === false ? ', and deploys when the check passes.' : '. Nothing goes live.'}`
  const sends =
    env?.production === false
      ? ' and pushes it to a branch of its own'
      : ', pushes it to a branch of its own and opens the pull request'
  return `Your agent edits a copy of your code, runs it on this machine${sends}, without asking. Your CI runs on that push. Nothing goes live.`
}

/** The same in the question of "Do it for me": the whole way, to a deploy that production leaves to the person. */
export const autoAllows = (s: Status): string =>
  `Your agent takes ${s.project?.environment?.name ?? 'this environment'} to a deploy without asking: it works in a copy of your code, pushes your commits and its changes to a branch of its own and ${s.project?.environment?.production === false ? 'deploys when the check passes' : 'opens the pull request. You deploy it'}.`

/** The same beside "Publish with your agent", which is only of production. `it`: the commits that go. */
export const publishAllows = (it: string): string =>
  `Your agent runs ${it} here in a copy of your code, changes the copy only if something breaks, pushes it to a branch of its own and opens the pull request, without asking. Your CI runs on that push. You deploy it.`

export const sendLabel = (s: Status, kind: HandoffKind, normal: string) => {
  if (draftFirst(s, kind)) return 'Open chat'
  return followUp(s, kind) && !unsent(s.agent) ? 'Send to your agent' : normal
}

/** A page of an environment in the iii cloud console (default: the selected one): '' is its overview, else `config`, `deployments`, `deployments/<n>`, `new-environment`. */
export function envPageUrl(s: Status, page: string, env?: string): string | null {
  const p = s.project
  const name = env ?? p?.environment?.name
  if (!p?.team?.slug || !p.cloud_project?.slug || !name) return null
  return `${s.connection.cloud_url.replace(/\/$/, '')}/${p.team.slug}/${p.cloud_project.slug}/${name}${page ? `/${page}` : ''}`
}
/** Where a team's deleted projects and environments are listed in the iii cloud console; null when the team is not known. */
export function deletionsUrl(s: Status, teamSlug: string | null | undefined): string | null {
  return teamSlug ? `${s.connection.cloud_url.replace(/\/$/, '')}/${teamSlug}/deletions` : null
}

/**
 * O1: a console setting in short words. `web` from `serve`, `container`, `port`, `api.prefix` and `access`
 * ("serves web on 3000 · team only"); any other setting as compact JSON.
 */
export function settingWords(setting: string, v: unknown): string {
  if (v == null) return 'not set'
  if (setting !== 'web' || typeof v !== 'object') return JSON.stringify(v)
  const w = v as {
    serve?: string
    container?: string
    port?: number
    directory?: string
    access?: string
    api?: { prefix?: string | null }
  }
  const api = w.api && 'prefix' in w.api ? (w.api.prefix ? `API under ${w.api.prefix}` : 'no API prefix') : null
  return [
    w.serve === 'static'
      ? `serves static files from ${w.directory ?? 'the build'}`
      : `serves ${w.container ?? 'the detected container'}${w.port ? ` on ${w.port}` : ''}`,
    api,
    w.access === 'team' ? 'team only' : w.access === 'public' ? 'public' : null,
  ]
    .filter(Boolean)
    .join(' · ')
}
/** O1: the file opens to the public what the console keeps to the team. */
export const opensToPublic = (o: { console: unknown; file: unknown }) =>
  (o.console as { access?: string } | null)?.access === 'team' &&
  (o.file as { access?: string } | null)?.access === 'public'

/** O2: the local config folder a LOCAL_CONFIG_NOT_SET problem names (its excerpt's `directory:`), else null. */
export function configDir(p: Problem | null | undefined): string | null {
  const line = p?.excerpt?.lines.find((l) => /^\s*directory:/.test(l))
  return (
    line
      ?.replace(/^\s*directory:\s*/, '')
      .replace(/^['"]|['"]$/g, '')
      .trim() || null
  )
}

/** The check says iii cloud wants a fresh sign-in even though the connection looks alive. */
export const signInRequired = (s: Status) => !!s.check?.problems.some((p) => p.code === 'SIGN_IN_REQUIRED')

export const needsAction = (d: Deploy) => d.status === 'needs_action'
/**
 * iii cloud holds it because its plan has blocking issues (an error of the validation stage): it never starts and can
 * never be confirmed; a fixed commit replaces it. It waits for no one's confirmation and locks nothing.
 */
export const planHeld = (d: Deploy) => needsAction(d) && d.error?.stage === 'validation'

/** What an environment serves: its newest ready deploy among the ones the worker knows (the selected env by default). */
export function servingDeploy(s: Status, envId = s.project?.environment?.id): Deploy | null {
  return s.deploys.find((d) => d.environment_id === envId && d.outcome === 'ready') ?? null
}

/** The branch an environment's assisted deploys push to (`project::own_branch`). */
export const ownBranch = (name: string) => `iii-cloud/${name}`

/**
 * How an environment gets a deploy, from production alone (`project::deploy_way`; both read
 * `tests/fixtures/deploy-way.json`). `own` is the branch an assisted environment moves to on its first deploy:
 * its branch is the default one, one another environment follows, or the default is unknown. `taken`: another
 * environment follows the branch it would push, so nothing is pushed. `envs` is the
 * project's environments, this one included.
 */
export type DeployWay = { way: 'pull_request' } | { way: 'assisted'; own: string | null; taken: boolean }
export function deployWay(
  base: string | null,
  env: { name: string; production: boolean; branch: string },
  envs: { name: string; branch: string }[],
): DeployWay {
  if (env.production) return { way: 'pull_request' }
  const own = ownBranch(env.name)
  const shared = envs.some((e) => e.name !== env.name && e.branch === env.branch)
  const moves = env.branch !== own && (base === null || base === env.branch || shared)
  const target = moves ? own : env.branch
  const taken = envs.some((e) => e.name !== env.name && e.branch === target)
  return { way: 'assisted', own: moves ? own : null, taken }
}

/** How the environment gets a deploy, decided from production alone (never from the hand-off's brief). */
export const wayOf = (s: Status, env: { name: string; production: boolean; branch: string }): DeployWay =>
  deployWay(defaultBranch(s), env, s.project?.environments ?? [])

export const ASSISTED = 'Check, then deploy'
/** What an assisted deploy is, for the person. */
export const assistedHow = () => 'Each deploy is checked here first, then goes live when you confirm it.'
/** What a production environment is, for the person. */
export const pullRequestWay = (branch: string) => `Deploys when a pull request into ${branch} is merged.`

/** The head of an environment's branch on GitHub, as the last refresh read it (`null` when unknown). */
export function envHead(s: Status, envId = s.project?.environment?.id): string | null {
  for (const p of s.project?.cloud_projects ?? []) {
    const e = p.environments?.find((x) => x.id === envId)
    if (e) return e.head ?? null
  }
  return null
}

/** The person's role on the project's team (`Owner`, `Admin`, `Developer`…), as iii cloud reports it. */
export function roleOf(s: Status): string | null {
  const teams = s.connection.teams
  // A project of a team the account isn't in has no role here: never another team's.
  return teams.find((t) => t.id === s.project?.team?.id)?.role ?? null
}

export type RowTone = 'ok' | 'alert' | 'live' | 'edge' | 'warn'
export function stageTone(status: string): RowTone {
  if (/pass|ready|succe|complete|done|ok/i.test(status)) return 'ok'
  if (/fail|error/i.test(status)) return 'alert'
  if (/run|progress|active/i.test(status)) return 'live'
  if (/action|wait/i.test(status)) return 'warn'
  return 'edge'
}

export type DeployRow = { key: string; label: string; detail: string | null; time: string; tone: RowTone }
/** The six cloud stages plus the derived release row (after config and secrets). */
export function deployRows(d: Deploy): DeployRow[] {
  const failed = d.outcome === 'failed' || d.outcome === 'no_route'
  const rows: DeployRow[] = d.stages.map((s) => {
    const tone = stageTone(s.status)
    const ms = s.started_at && s.finished_at ? Date.parse(s.finished_at) - Date.parse(s.started_at) : null
    return {
      key: s.name,
      label: cloudStageLabel(s.name),
      detail: s.detail,
      tone,
      time:
        tone === 'live' ? 'live' : tone === 'edge' ? (failed ? 'not reached' : 'next') : ms != null ? duration(ms) : '',
    }
  })
  if (d.release_row) {
    const at = rows.findIndex((r) => r.key === 'config_secrets')
    const tone = stageTone(d.release_row.status)
    rows.splice(at + 1, 0, {
      key: 'release',
      label: 'Release command',
      detail: null,
      tone,
      time: tone === 'live' ? 'live' : d.release_row.duration_ms != null ? duration(d.release_row.duration_ms) : '',
    })
  }
  return rows
}

/** The canvas's five stages: the cloud's seven steps (config, secrets and the release command share one). */
export const STAGE_GROUPS: [key: string, short: string, names: string[]][] = [
  ['plan', 'Plan', ['validation']],
  ['build', 'Build', ['build']],
  ['data', 'Database and secrets', ['resources', 'config_secrets', 'release']],
  ['workers', 'Workers', ['workers']],
  ['routes', 'Address', ['routes_tls']],
]

export type StageRow = {
  key: string
  short: string
  tone: RowTone
  detail: string | null
  time: string
  /** What its steps took (a failed one: until it stopped; the release command included); null when none has a time. */
  ms: number | null
  /** When its first step started; null before one has. */
  from: number | null
}
/** A deployment's stages as the canvas has them (`Plan · Build · Database and secrets · Workers · Address`). */
export function stageRows(d: Deploy): StageRow[] {
  const failed = isFailedDeploy(d)
  const steps = [
    ...d.stages.map((s) => ({
      name: s.name,
      tone: stageTone(s.status),
      detail: s.detail,
      ms:
        s.started_at && (s.finished_at ?? (stageTone(s.status) === 'alert' ? d.finished_at : null))
          ? Date.parse((s.finished_at ?? d.finished_at) as string) - Date.parse(s.started_at)
          : null,
      from: s.started_at ? Date.parse(s.started_at) : null,
    })),
    ...(d.release_row
      ? [
          {
            name: 'release',
            tone: stageTone(d.release_row.status),
            detail: null,
            ms: d.release_row.duration_ms,
            from: null,
          },
        ]
      : []),
  ]
  const known = new Set(STAGE_GROUPS.flatMap(([, , names]) => names))
  const groups = [
    ...STAGE_GROUPS,
    ...steps
      .filter((x) => !known.has(x.name))
      .map((x): (typeof STAGE_GROUPS)[number] => [x.name, cloudStageLabel(x.name), [x.name]]),
  ]
  return groups.flatMap(([key, short, names]) => {
    const part = steps.filter((x) => names.includes(x.name))
    if (!part.length) return []
    const tones = part.map((x) => x.tone)
    const tone: RowTone = tones.includes('alert')
      ? 'alert'
      : tones.includes('live')
        ? 'live'
        : tones.every((t) => t === 'ok')
          ? 'ok'
          : tones.includes('warn')
            ? 'warn'
            : tones.includes('ok') && !failed
              ? 'live'
              : 'edge'
    const detail = part.find((x) => x.detail)?.detail ?? null
    const ms = part.reduce((sum, x) => sum + (x.ms ?? 0), 0)
    const took = part.some((x) => x.ms != null) ? duration(ms) : null
    const time =
      tone === 'live'
        ? 'running'
        : tone === 'edge'
          ? failed
            ? 'not run'
            : 'next'
          : [detail, tone === 'alert' ? null : took].filter(Boolean).join(' · ')
    const starts = part.flatMap((x) => (x.from == null ? [] : [x.from]))
    return [
      {
        key,
        short,
        tone,
        detail,
        time,
        ms: part.some((x) => x.ms != null) ? ms : null,
        from: starts.length ? Math.min(...starts) : null,
      },
    ]
  })
}

/** First letter upper-cased. */
export const cap = (s: string) => s.charAt(0).toUpperCase() + s.slice(1)

/** A percentage as the cloud writes it, everywhere: 0%, 0.01%, 0.23%, 4.1%, 5%, 100%. */
export const percent = (p: number) =>
  `${p === 0 ? 0 : p < 1 ? Math.max(0.01, Math.round(p * 100) / 100) : Math.round(p * 10) / 10}%`

/** The agent states that count as the agent being at work. */
export const ACTIVE_AGENT: AgentState[] = ['starting', 'working', 'waiting_for_you', 'waiting', 'stalled']
/** An agent is at work for this environment (the one test "Do it for me" and the cards share). */
export const agentOn = (s: Status) => !!s.agent && ACTIVE_AGENT.includes(s.agent.state)

/** "2 min 50 s", "3 min", "11 s": a length of time to the second, as the canvas writes it. */
export function lapse(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000))
  if (s < 60) return `${s} s`
  const [m, r] = [Math.floor(s / 60), s % 60]
  return r ? `${m} min ${r} s` : `${m} min`
}

/** The canvas's five stages, in order. */
export const STAGE_KEYS = STAGE_GROUPS.map(([key]) => key)

/** A cloud deployment that went live, with what each of the five stages took. */
export type WentLive = { number: number; ms: Record<string, number>; total: number }

/** The five stages' times from iii cloud's list; null when one has no time (a rollback skips the build). */
function listedMs(stages: NonNullable<CloudDeployment['stages']>): Record<string, number> | null {
  const ms: Record<string, number> = {}
  for (const s of stages) {
    if (!s.started_at || !s.finished_at) continue
    const key = stageKeyOf(s.name)
    ms[key] = (ms[key] ?? 0) + Date.parse(s.finished_at) - Date.parse(s.started_at)
  }
  return STAGE_KEYS.every((k) => ms[k] != null) ? ms : null
}

/** The last `n` deployments of the list that went live (`ready`, newest first by when it was created) other than `except`, with all five times. */
export function lastWentLive(list: CloudDeployment[] | undefined, except: string | null, n = 3): WentLive[] {
  return (list ?? [])
    .filter((d) => d.status === 'ready' && d.id !== except)
    .sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at))
    .flatMap((d) => {
      const ms = d.stages ? listedMs(d.stages) : null
      return ms ? [{ number: d.number, ms, total: Object.values(ms).reduce((a, b) => a + b, 0) }] : []
    })
    .slice(0, n)
}

/** "Usually": the median of each stage over the last 3 deploys that went live; a stage none timed is not listed (bars draw 10 s). */
export function usualOf(past: WentLive[]): Usual {
  const out: Usual = {}
  for (const key of STAGE_KEYS) {
    const v = past.map((p) => p.ms[key]).sort((a, b) => a - b)
    if (v.length) out[key] = Math.round((v[Math.floor((v.length - 1) / 2)] + v[Math.floor(v.length / 2)]) / 2)
  }
  return out
}

/** The same, from the page's own deployments (`Deploy`, newest first): ready, not a rollback, all five stages timed. */
export function wentLiveOf(deploys: Deploy[], n = 3): WentLive[] {
  return deploys
    .filter((d) => d.outcome === 'ready' && d.type !== 'rollback')
    .flatMap((d) => {
      const ms = Object.fromEntries(STAGE_GROUPS.map(([key, , names]) => [key, groupMs(d, names)]))
      return STAGE_KEYS.every((k) => ms[k] > 0)
        ? [{ number: d.number, ms, total: Object.values(ms).reduce((a, b) => a + b, 0) }]
        : []
    })
    .slice(0, n)
}

/** "2 min 50 s to 3 min 20 s": the shortest and the longest of those deploys; null when they agree or are fewer than two. */
export function totalsRange(past: WentLive[]): string | null {
  const t = past.map((p) => p.total)
  const [lo, hi] = [Math.min(...t), Math.max(...t)]
  return t.length > 1 && lo !== hi ? `${lapse(lo)} to ${lapse(hi)}` : null
}

const FAILURE_WORDS: Record<string, string> = {
  OOMKilled: 'ran out of memory',
  CrashLoopBackOff: 'keeps crashing',
  ImagePullBackOff: "its image can't be pulled",
  ErrImagePull: "its image can't be pulled",
  NO_ROUTE: 'serves no route',
  no_route: 'serves no route',
  HEALTHCHECK_FAILED: "the healthcheck doesn't answer",
  WORKERS_NOT_READY: "didn't connect in time",
  BUILD_FAILED: "didn't build",
  RELEASE_FAILED: "couldn't finish its release step",
  ENV_WRITE_FAILED: "couldn't get its values",
}
/** "registry ran out of memory": the worker and what happened to it, in words. */
export const failureWords = (e: { worker: string | null; code: string }) =>
  `${e.worker ? `${e.worker} ` : ''}${FAILURE_WORDS[e.code] ?? (e.worker ? 'failed' : 'something failed')}`

// One label per stage: the five of `STAGE_GROUPS` (Plan, Build, Database and secrets, Workers, Address), whichever screen says it.
const groupLabel = (stage: string) =>
  STAGE_GROUPS.find(([, , names]) => names.includes(stage))?.[1] ?? cloudStageLabel(stage)
export const failedStage = (d: Deploy) =>
  d.error ? groupLabel(d.error.stage) : d.failure ? groupLabel(d.failure.stage) : 'a stage'

export const isFailedDeploy = (d: Deploy) => d.outcome === 'failed' || d.outcome === 'no_route'

/** A deploy of the environment is still going: what the check and the review say instead of deploying over it. */
export const deployBusy = (s: Status, d: Deploy, env: string) => ({
  headline: `Deployment #${d.number} to ${env} is already running`,
  detail: `It started ${deployOrigin(s, d).origin} ${ago(d.created_at)}. Starting yours now would replace it.`,
})

/** A bare code is not a title: "LOCK_MISSING" reads "Lock missing". */
export function problemTitle(p: Problem): string {
  if (p.title && p.title !== p.code) return p.title
  if (p.code === 'DATABASE_NOT_MANAGED') return 'The database should come from iii cloud'
  const words = p.code.toLowerCase().replace(/_/g, ' ')
  return words.charAt(0).toUpperCase() + words.slice(1)
}

/** A cloud plan's blocking codes named in a hint ("…issues: LOCK_MISSING, INVALID_COMPOSE_FILE."), in the page's words. */
export function planCodeWords(s: Status, hint: string | null): string[] {
  const codes = hint?.match(/issues?:\s*([A-Z][A-Z0-9_]*(?:,\s*[A-Z][A-Z0-9_]*)*)/)?.[1].split(/,\s*/) ?? []
  return codes.map((code) => {
    const p = s.check?.problems.find((x) => x.code === code)
    return p ? problemTitle(p) : problemTitle({ code, title: code } as Problem)
  })
}

/** The deployment row a cloud stage belongs to (`validation` is `plan`). */
export const stageKeyOf = (name: string) => STAGE_GROUPS.find(([, , names]) => names.includes(name))?.[0] ?? name

/** The cloud's message without the `CODE · ` prefix older checks carried. */
export function problemDetail(p: Problem): string | null {
  const d = p.detail?.startsWith(`${p.code} · `) ? p.detail.slice(p.code.length + 3) : p.detail
  return d || null
}

/** A person-owned variable the page never asks for: a database URL (iii cloud provides it) or one noted as not needed. */
export function hiddenPerson(s: Status, p: Problem): boolean {
  if (p.owner !== 'person' || p.code !== 'LOCAL_VARIABLE_UNSET') return false
  const name = variableName(p)
  if (!name) return false
  // A database name the worker still lists here is the person's: iii cloud has a value for it, or they keep it outside.
  return s.secrets.some((r) => r.name === name && r.mode === 'not_needed')
}

/** The codes about a variable or a secret of the environment: set where they are listed (Secrets & variables), never rows of the check. */
export const VALUE_CODES = new Set(['EMPTY_DEFAULT_VARIABLE', 'SECRET_MISSING', 'LOCAL_VARIABLE_UNSET'])

/**
 * A variable or a secret the PERSON sets: the values card's, never a row of the check. (The agent's own, such as the
 * database's, stay in its list.)
 */
export const isPersonValue = (p: { code: string; owner: Problem['owner'] }) =>
  VALUE_CODES.has(p.code) && p.owner === 'person'

/** Deploy can go: the worker's own answer (`Check.deployable`, its `is_deployable`); a ready check always can. */
export const deployableCheck = (c: Check): boolean => c.deployable ?? c.ready

/**
 * The one list every count comes from: the current check's problems that still need someone, without the person's
 * values (`withValues` keeps them, for the hand-off's own comparison and count).
 * Person warnings (decisions with defaults) stop counting once the check is ready.
 */
export function openProblems(s: Status, withValues = false): Problem[] {
  const c = s.check
  if (!c) return []
  // A name skipped for now never counts, unless iii cloud still blocks on it (SECRET_MISSING).
  return c.problems.filter(
    (p) =>
      p.owner !== 'none' &&
      (withValues || !isPersonValue(p)) &&
      !hiddenPerson(s, p) &&
      !(p.skipped && p.severity !== 'block') &&
      !(c.ready && p.owner === 'person' && p.severity !== 'block'),
  )
}

/** The name a LOCAL_VARIABLE_UNSET problem asks a value for, from its title or detail. */
export function variableName(p: { title: string; detail: string | null; code: string | null }): string | null {
  const m = `${p.title} ${p.detail ?? ''}`.match(/\b([A-Z_][A-Z0-9_]{2,})\b/)
  return m && m[1] !== p.code ? m[1] : null
}

/** Where the details live: the person's chat message stays one plain sentence. */
export const HANDOFF_POINTER = 'Details: iii-cloud::handoff::brief · skill iii://iii-cloud'

/** "1 commit", "3 commits"; `many` for an irregular plural. */
export const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`

/** What the person says to the agent: a plain sentence. The problems, fixes and paths are in `status`. */
export function handoffMessage(s: Status): string {
  // Only the agent's: the person's values are theirs to set, not "problems" for the agent to fix.
  const n = openProblems(s).filter((p) => p.owner === 'agent').length
  const what = envName(s) || s.project?.repository || 'this project'
  return n
    ? `Make ${what} ready for iii cloud: fix the ${plural(n, 'problem', 'problems')} from the latest check.`
    : `Make ${what} ready for iii cloud.`
}

/** The sentence for fixing only some items: one names it, several are counted. */
export function scopedMessage(s: Status, ids: string[]): string {
  const what = envName(s) || s.project?.repository || 'this project'
  if (ids.length !== 1) return `Fix ${plural(ids.length, 'problem', 'problems')} for iii cloud in ${what}.`
  const title = ids[0] === 'local_run' ? 'the failed local run' : s.check?.problems.find((p) => p.id === ids[0])?.title
  return `Fix ${title ?? 'this problem'} for iii cloud in ${what}.`
}

/** The whole way, as the person would say it. */
export function autoMessage(s: Status, mode: AutoMode): string {
  const what = envName(s) || s.project?.repository || 'this project'
  return mode === 'test'
    ? `Take ${what} to iii cloud the whole way, just to see the deploy work.`
    : `Take ${what} to iii cloud the whole way, ready for production.`
}

/**
 * What the chat of a check or of "Do it for me" is called, short, as the worker names its own ("Fix #8 · production"):
 * by the person's commits when one of them goes, else by the agent's work alone. In production, the commits only their
 * folder has stay in it.
 */
export function workName(s: Status): string {
  const { environment: env, checkout } = s.project ?? {}
  if (!env) return 'iii cloud'
  const stay = env.production ? (checkout?.unsent ?? []) : []
  // With nothing live, all there is goes.
  const goes = checkout?.not_served?.some((c) => !stay.some((x) => x.sha === c.sha)) ?? true
  return `${goes ? 'Publish commits' : 'Prepare the deploy'} · ${env.name}`
}

/** The mode to recommend: a test while the environment is not production (or not imported yet). */
export const recommendedMode = (s: Status): AutoMode => (s.project?.environment?.production ? 'production' : 'test')

export type ImportChoice = { path: string; environment: string | null }

export function importMessage(s: Status, choice?: ImportChoice): string {
  const p = s.project
  const name = p?.repository ?? 'this repository'
  if (choice) return `Import ${name} with ${choice.path}${choice.environment ? ` as ${choice.environment}` : ''}.`
  return `Import ${name} into iii cloud${p?.team ? ` (team ${p.team.name})` : ''}.`
}

/** A branch in a GitHub URL's path: its slashes stay, what a URL reads as its own (`#`, `?`, `%`) is escaped. */
export const refPath = (ref: string) => ref.split('/').map(encodeURIComponent).join('/')

/** The compose file an environment checks and deploys: its manifest, else the root file. */
export const composeFile = (manifest: string | null | undefined) => manifest || 'worker-compose.yaml'

/** A compose file under a test, fixture or example folder (the same rule as the worker's list order): never the default. */
export const looksLikeTest = (path: string) =>
  path
    .split('/')
    .slice(0, -1)
    .some((d) => ['test', 'tests', '__tests__', 'fixtures', 'examples', 'e2e'].includes(d.toLowerCase()))

/** The compose file to recommend: not a test file while another exists, then one with a cloud section, then the shallowest, then by name. */
export function bestFile<T extends { path: string; has_cloud_block?: boolean | null }>(files: T[]): T | undefined {
  const key = (f: T) => [looksLikeTest(f.path) ? 1 : 0, f.has_cloud_block ? 0 : 1, f.path.split('/').length]
  return [...files].sort((a, b) => {
    const [x, y] = [key(a), key(b)]
    return x[0] - y[0] || x[1] - y[1] || x[2] - y[2] || a.path.localeCompare(b.path)
  })[0]
}

/** The compose file the work is on: the worker's answer (`work_file`: the latest check's file, unless the
    environment's file was changed since, e.g. in the console), else the environment's. `switches`: it is not the
    environment's, so the environment moves to it when the person confirms the deploy. */
export function appFile(s: Status): { path: string; switches: boolean; note: string | null } {
  const current = composeFile(s.project?.environment?.manifest)
  const path = s.work_file || current
  const switches = path !== current
  return {
    path,
    switches,
    note: switches
      ? `${s.project?.environment?.name ?? 'The environment'} switches to it when you confirm the deploy`
      : null,
  }
}

/** A page check names its file (the page's own), so it can also go back to the environment's. */
export function withAppFile(s: Status, payload: Record<string, unknown> = {}): Record<string, unknown> {
  return { ...payload, manifest: appFile(s).path }
}

/** Why the picker can't take a file. */
export const COMPOSE_ISSUE: Record<string, string> = {
  NOT_WORKER_COMPOSE: 'not a worker-compose*.yaml',
}

export function pullRequestMessage(s: Status): string {
  return `${envName(s) || 'This project'} is ready: open the pull request for it.`
}

export function fixMessage(d: Deploy, s: Status): string {
  const [sha, env] = [sha7(d.commit.sha), envName(s) || 'this environment']
  return `${planHeld(d) ? `iii cloud's plan blocks ${sha} on ${env}` : `The deploy ${sha} of ${env} failed at ${failedStage(d)}`}. Fix it.`
}

/** A function result as the card gets it: the `details` of the harness envelope, null on an error. */
export function unwrapDetails(output: unknown): Record<string, unknown> | null {
  let v = output
  if (typeof v === 'string') {
    try {
      v = JSON.parse(v)
    } catch {
      return null
    }
  }
  if (!v || typeof v !== 'object') return null
  if ('error' in v && (v as { error?: unknown }).error) return null
  if ((v as { isError?: unknown }).isError) return null
  const d = unwrapEnvelope(v)
  return d && typeof d === 'object' && !Array.isArray(d) ? (d as Record<string, unknown>) : null
}

/**
 * The worker adds " (HTTP n)" and " Fix: ..." to every message for the agent: they go into `status` and `fix`,
 * and the message stays the sentence the person can read.
 */
export const workerError = (err: unknown, code: string | undefined, message: string): WorkerError => {
  const e = err as { fix?: unknown; status?: unknown } | null
  const fix = message.match(/\s+Fix: ([\s\S]*)$/)
  const rest = fix ? message.slice(0, fix.index) : message
  const http = rest.match(/\s+\(HTTP (\d{3})\)$/)
  return {
    code: code ?? 'ERROR',
    message: missingWorker(rest) ?? (http ? rest.slice(0, http.index) : rest).trim(),
    status: typeof e?.status === 'number' ? e.status : http ? Number(http[1]) : undefined,
    fix: typeof e?.fix === 'string' ? e.fix : fix?.[1].trim(),
  }
}

let switchedFrom: string | null = null
/** Set to who was signed in when Switch account is confirmed (`useLeave` does it), `null` once they are not waiting: the sign-in screen names them. */
export const setSwitchedFrom = (who: string | null) => {
  switchedFrom = who
}
/** Who was signed in when the person chose Switch account, while that sign-in waits. */
export const getSwitchedFrom = () => switchedFrom

/** A role as the person reads it: 'owner' is Owner; nothing gives nothing. */
export const roleLabel = (role: string | null | undefined): string =>
  role ? role.charAt(0).toUpperCase() + role.slice(1) : ''

/** The header description: who is signed in, and for which team or key. */
export function whoLine(s: Status): string {
  const c = s.connection
  // The Home notice says the sign-in expired: the header agrees.
  if (c.status === 'expired') return 'Sign-in expired'
  if (!isConnected(c)) return 'Not signed in'
  // A team is named only when the connection lists it: the project's team may be one this account isn't in.
  const id = c.api_key ? c.api_key.team_id : (s.project?.team?.id ?? c.teams[0]?.id)
  const name = c.teams.find((t) => t.id === id)?.name
  if (c.api_key) return `API key${name ? ` · ${name}` : ''}`
  const who = whoName(c, 'Signed in')
  return `${who}${name ? ` · team ${name}` : ''}`
}

/** The account as the header, the switch dialog and Home name it: the name, else the email. */
export const whoName = (c: Connection, fallback: string) => c.user?.name || c.user?.email || fallback

export function expiresIn(c: Connection, now = Date.now()): string {
  if (!c.expires_at) return ''
  const days = Math.round((Date.parse(c.expires_at) - now) / 86_400_000)
  return days > 0 ? `${days} days` : 'expires today'
}

/** A database connection string is never the person's to type: iii cloud provides the database. */
export const isDatabaseVar = (name: string) => {
  const n = name.toUpperCase() // the worker's `database_shaped` (src/local.rs)
  return (
    n.endsWith('DATABASE_URL') ||
    n.endsWith('DB_URL') ||
    (n.startsWith('DATABASE_') && n.endsWith('_URL')) ||
    (n.startsWith('POSTGRES') && n.includes('URL')) ||
    (n.startsWith('PG') && n.endsWith('URL'))
  )
}

/** The sentence about a Postgres the deploy creates, from the plan; null when the plan has none. */
export function postgresNote(s: Status): string | null {
  const has = s.check?.plan.confirmations.resources.some((r) => /postgres/i.test(r.kind))
  return has ? `iii cloud creates a Postgres database for ${envName(s)}. You confirm it when you deploy.` : null
}

/** Deploy refusals that mean the check no longer holds: the only way on is to check again. */
export const CHECK_AGAIN = new Set([
  'NOT_READY',
  'MAIN_MOVED',
  'PLAN_CHANGED',
  'PR_HEAD_CHANGED',
  'SOURCE_CHANGED',
  'VALUES_CHANGED',
])

/** How a plan's resource kinds read. */
export const RESOURCE_KIND: Record<string, string> = { postgres: 'Postgres', redis: 'Redis', rabbitmq: 'RabbitMQ' }

/** The median time of an environment's deploys that went live; null before the first one. */
export function typicalDeployMs(s: Status, envId: string): number | null {
  const took = s.deploys
    .filter((d) => d.environment_id === envId && d.outcome === 'ready' && d.finished_at)
    .map((d) => Date.parse(d.finished_at as string) - Date.parse(d.created_at))
    .sort((a, b) => a - b)
  return took.length ? took[Math.floor(took.length / 2)] : null
}

/** "4 to 6": the spread, in whole minutes, of the environment's last five deploys that went live; null when they agree. */
export function recentDeployRange(s: Status, envId: string): string | null {
  const mins = s.deploys
    .filter((d) => d.environment_id === envId && d.outcome === 'ready' && d.finished_at)
    .slice(0, 5)
    .map((d) => Math.max(1, Math.round((Date.parse(d.finished_at as string) - Date.parse(d.created_at)) / 60_000)))
  const [lo, hi] = [Math.min(...mins), Math.max(...mins)]
  return mins.length > 1 && lo !== hi ? `${lo} to ${hi}` : null
}

export const minutesLabel = (ms: number) => {
  const min = Math.max(1, Math.round(ms / 60_000))
  return min < 60 ? `${min} min` : `${Math.floor(min / 60)} h ${min % 60} min`
}

export type CheckRow = {
  id: string
  /** The current problem's id, when it is still open. */
  pid: string | null
  title: string
  code: string | null
  owner: string
  fixed: boolean
  /** Where it is (the brief's, for a fixed row), to group and deduplicate rows. */
  file: string | null
  line: number | null
  detail: string | null
}

/** A problem's identity across checks: title, file and the YAML path its detail names; never the line (it shifts). */
const briefKey = (title: string, file: string | null, detail: string | null) =>
  `${title}|${file ?? ''}|${detail?.match(/\(at ([^()]+)\)\s*$/)?.[1] ?? ''}`

/**
 * "N of M fixed": the problems the hand-off was made for (from `status.handoff_brief`) marked fixed once
 * gone from the current check. Problems that appeared since follow. No brief: the plain current list.
 */
export function checklist(s: Status): { rows: CheckRow[]; fixed: number; counted: boolean } {
  const open = openProblems(s)
  const brief = s.handoff_brief?.kind === 'ready' ? s.handoff_brief : null
  if (!brief) {
    return {
      rows: open.map((p) => ({
        id: p.id,
        pid: p.id,
        title: problemTitle(p),
        code: p.code,
        owner: p.owner,
        fixed: false,
        file: p.file,
        line: p.line,
        detail: p.detail,
      })),
      fixed: 0,
      counted: false,
    }
  }
  // The comparison includes the person's values (the brief holds them): one still open is not "fixed", and the
  // values card shows it, so its row is dropped below.
  // Two problems may share a key (the same title in one file): each brief row takes one of them, in order.
  const now = new Map<string, Problem[]>()
  for (const p of openProblems(s, true)) {
    const k = briefKey(problemTitle(p), p.file, p.detail)
    now.set(k, [...(now.get(k) ?? []), p])
  }
  const taken = new Map<string, number>()
  const rows: CheckRow[] = [
    ...(s.check_baseline ?? brief.agent_problems).map((b) => ({ b, owner: 'agent' })),
    ...brief.person_problems.map((b) => ({ b, owner: 'person' })),
  ]
    // The person's values are the values card's, whatever became of them since: not rows to match, never "fixed".
    .filter(({ b, owner }) => !(b.code && VALUE_CODES.has(b.code) && owner === 'person'))
    .map(({ b, owner }) => {
      const key = briefKey(b.title, b.file, b.detail)
      const p = now.get(key)?.shift()
      // Two rows of one key stay two rows (the id is a React key).
      const n = (taken.get(key) ?? 0) + 1
      taken.set(key, n)
      return {
        id: n > 1 ? `${key}|${n}` : key,
        pid: p?.id ?? null,
        title: b.title,
        code: p?.code ?? null,
        owner,
        fixed: !p,
        file: p?.file ?? b.file,
        line: p?.line ?? b.line,
        detail: p?.detail ?? b.detail,
      }
    })
  for (const left of now.values())
    for (const p of left) {
      if (isPersonValue(p)) continue
      rows.push({
        id: p.id,
        pid: p.id,
        title: problemTitle(p),
        code: p.code,
        owner: p.owner,
        fixed: false,
        file: p.file,
        line: p.line,
        detail: p.detail,
      })
    }
  const shown = rows.filter((r) => !(r.code && VALUE_CODES.has(r.code) && r.owner === 'person'))
  return { rows: shown, fixed: shown.filter((r) => r.fixed).length, counted: true }
}

/** `/home/you/x` reads `~/x`. */
export const tilde = (path: string) => path.replace(/^\/(?:home|Users)\/[^/]+(?=\/|$)/, '~')

/** The cloud project's name, else the repository: what the person calls the selected project. */
export const projectName = (s: Status) => s.project?.cloud_project?.name ?? s.project?.repository ?? ''

/** Fields holding a typed value nobody saved yet (`useDraft`): leaving the page asks first. */
export const drafts = new Set<symbol>()

/**
 * What waits on the person in the selected project, as clauses: the agent's question, a secret to enter, a
 * deploy of the selected environment that iii cloud holds. Leaving keeps them; the page just stops showing them.
 */
export function whatWaits(s: Status): string[] {
  const typed = drafts.size > 0
  const secrets = s.secrets.filter((r) => r.state === 'waiting').length
  const held = s.deploys.find((d) => d.environment_id === s.project?.environment?.id && needsAction(d))
  return [
    s.agent?.state === 'waiting_for_you' && !s.agent.unreachable && !chatDidntStart(s)
      ? heldCall(s.agent)
        ? 'your agent waits for your OK'
        : 'your agent has a question'
      : null,
    secrets ? `${plural(secrets, 'secret')} ${secrets === 1 ? 'is' : 'are'} waiting` : null,
    held ? `deploy #${held.number} needs your action` : null,
    typed ? 'what you typed is not saved' : null,
  ].filter((w): w is string => !!w)
}

// ---- stage bars, the rollback and the watch (canvas "Next") ----

/** 3 min 14 s, 58 s, 24 h, 1 h 5 min. */
export function took(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000))
  if (s >= 3600) return `${Math.floor(s / 3600)} h${Math.floor(s / 60) % 60 ? ` ${Math.floor(s / 60) % 60} min` : ''}`
  return s < 60 ? `${s} s` : `${Math.floor(s / 60)} min${s % 60 ? ` ${s % 60} s` : ''}`
}

/** How long each canvas stage (`STAGE_GROUPS` key) usually takes. */
export type Usual = Record<string, number>

const groupSteps = (d: Deploy, names: string[]) => d.stages.filter((x) => names.includes(x.name))
/** What `dealtIn` reads: the worker's record or iii cloud's list (Home has only the latter). */
type Timed = Pick<Deploy, 'created_at' | 'finished_at'> & {
  stages?: { name: string; started_at: string | null; finished_at: string | null }[]
  release_row?: Deploy['release_row']
  outcome?: string
}
const groupMs = (d: Timed, names: string[]) =>
  (d.stages ?? [])
    .filter((x) => names.includes(x.name))
    .reduce(
      (sum, x) => sum + (x.started_at && x.finished_at ? Date.parse(x.finished_at) - Date.parse(x.started_at) : 0),
      names.includes('release') ? (d.release_row?.duration_ms ?? 0) : 0,
    )

/**
 * A deployment's stages as the bar draws them: what each took; the one going, to what it usually takes (or what
 * it already took, if more) with the share spent; those still to come, to what they usually take. A stage that
 * never ran (a rollback builds nothing, a failure stops the rest) is not drawn, unless `drawRest`: the failure's bar shows all five.
 */
export function barParts(d: Deploy, usual: Usual = {}, now = Date.now(), drawRest = false): BarPart[] {
  const running = d.outcome === 'running'
  const parts: BarPart[] = []
  for (const r of stageRows(d)) {
    const names = STAGE_GROUPS.find(([k]) => k === r.key)?.[2] ?? [r.key]
    const steps = groupSteps(d, names)
    if (steps.length && steps.every((x) => x.status === 'skipped')) continue
    const state = r.tone === 'ok' ? 'done' : r.tone === 'live' ? 'run' : r.tone === 'alert' ? 'failed' : 'next'
    if (state === 'next' && !running && !drawRest) continue
    if (state === 'done' || state === 'failed') {
      parts.push({ key: r.key, ms: groupMs(d, names), state })
    } else if (state === 'run') {
      const started = steps.map((x) => x.started_at).filter((t): t is string => !!t)
      const spent = started.length ? Math.max(0, now - Math.min(...started.map((t) => Date.parse(t)))) : 0
      const ms = Math.max(usual[r.key] ?? 10_000, spent)
      parts.push({ key: r.key, ms, state, fill: spent / ms })
    } else {
      parts.push({ key: r.key, ms: usual[r.key] ?? 10_000, state })
    }
  }
  return parts
}

/** A deployment of iii cloud's list as the page's own `Deploy`, for the bar: what `barParts` reads of it. */
export function barPartsOfCloud(d: CloudDeployment, usual: Usual, now: number): BarPart[] {
  const deploy = {
    ...d,
    stages: (d.stages ?? []).map((x) => ({
      name: x.name,
      status: x.status,
      detail: x.detail ?? null,
      started_at: x.started_at ?? null,
      finished_at: x.finished_at ?? null,
    })),
    release_row: null,
    // Only a deployment still moving is drawn going; a canceled one keeps what it ran, with nothing to come.
    outcome:
      d.status === 'failed'
        ? 'failed'
        : d.status === 'ready' || d.status === 'replaced'
          ? 'ready'
          : d.status === 'canceled'
            ? 'canceled'
            : 'running',
  } as unknown as Deploy
  return barParts(deploy, usual, now)
}

export const barTotal = (parts: BarPart[]) => parts.reduce((sum, p) => sum + p.ms, 0)

/** What is left of a bar's usual times: the going stage's unspent share and the stages to come. */
export const barLeft = (parts: BarPart[]) =>
  parts.reduce((sum, p) => sum + (p.state === 'run' ? p.ms * (1 - (p.fill ?? 0)) : p.state === 'next' ? p.ms : 0), 0)

/** The time a row of the list shows: so far for one going, else what its stages took (the bar's own total); '' when unknown. */
export function dealtIn(d: Timed, now = Date.now()): string {
  if (d.outcome === 'running') return took(now - Date.parse(d.created_at))
  const stages = STAGE_GROUPS.reduce((sum, [, , names]) => sum + groupMs(d, names), 0)
  if (stages > 0) return took(stages)
  // Replaced or canceled before any stage ran (it waited for an action): no time was spent deploying.
  if (d.outcome !== 'failed') return ''
  return d.finished_at ? took(Date.parse(d.finished_at) - Date.parse(d.created_at)) : ''
}

/** How long a deployment is watched after it goes live. */
export const WATCH_MS = 600_000

/**
 * What iii cloud knows of the health of what went live at `since`. It answers `down` of an environment it has not
 * looked at yet too, as of a moment before that or with no worker: that says nothing of what is live (D-205).
 */
export function healthNow<H extends { status: string; checked_at: string; workers?: unknown[] }>(
  health: H | null | undefined,
  since: string | null | undefined,
): H | null {
  if (health?.status !== 'down') return health ?? null
  const before = !!since && Date.parse(health.checked_at) < Date.parse(since)
  return before || health.workers?.length === 0 ? null : health
}

/** Restarts of the workers since `since`, from iii cloud's health: the marks on the timeline, and how many per worker. */
export function watchOf(h: Health | null | undefined, since: string) {
  const at = Date.parse(since)
  const events = (h?.events ?? []).filter((e) => e.worker && Date.parse(e.at) >= at)
  const marks = events
    .filter((e) => e.type === 'restart')
    .map((e) => ({ at: e.at, worker: e.worker as string }))
    .sort((a, b) => Date.parse(a.at) - Date.parse(b.at))
  const count = (w: string) => marks.filter((m) => m.worker === w).length
  const looping = (h?.workers ?? []).filter((w) => w.crashloop).map((w) => w.worker)
  // Restarting: twice in the window, or iii cloud says it loops. Most restarts first.
  const names = [...new Set([...marks.map((m) => m.worker), ...looping])]
    .filter((w) => count(w) >= 2 || looping.includes(w))
    .sort((a, b) => count(b) - count(a))
  const why = (w: string) => [...events].reverse().find((e) => e.worker === w && e.type !== 'restart')?.detail ?? null
  return { marks, count, names, why, last: marks.at(-1)?.at ?? null }
}

/**
 * The deployment a rollback from the page goes back to: the newest one that went live before the one serving.
 * None while a deployment is going or waits (the list then has no way back drawn), or when nothing served.
 */
export function rollbackTarget(cloud: CloudDeployment[] | null | undefined): CloudDeployment | null {
  const live = cloud?.find((d) => d.current)
  if (!cloud || !live) return null
  if (cloud.some((d) => ['queued', 'in_progress', 'needs_action'].includes(d.status))) return null
  return cloud.find((d) => d.status === 'ready' && !d.current && d.number < live.number) ?? null
}

/** How many deployments the environment's list shows. */
export const LIST_SHOWN = 10

/** What a stage is doing, for the line under a running bar ("Starting the workers"). */
export const DOING: Record<string, string> = {
  validation: 'Validating the plan',
  build: 'Building the image',
  resources: 'Creating resources',
  config_secrets: 'Applying config and secrets',
  release: 'Running the release command',
  workers: 'Starting the workers',
  routes_tls: 'Setting up the address',
}

/** The same for a canvas stage (`STAGE_GROUPS` key); the data stage says what it does last, config and secrets. */
export const doingOfGroup = (key: string): string | undefined => {
  const names = STAGE_GROUPS.find(([k]) => k === key)?.[2]
  return DOING[names?.[key === 'data' ? 1 : 0] ?? '']
}

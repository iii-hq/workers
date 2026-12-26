import type { CloudConnection, Federation, FederationChange, RemoteRequest } from './types'

/** Which drawing the Sharing view shows (A8a to A8f). */
export type Stage = 'not_installed' | 'signed_out' | 'linking' | 'off' | 'on' | 'removed' | 'error'

export function stageOf(f: Federation): Stage {
  switch (f.link.state) {
    case 'worker_missing':
      return 'not_installed'
    case 'signed_out':
      return 'signed_out'
    case 'linking':
    case 'pending':
      return 'linking'
    case 'removed':
      return 'removed'
    case 'error':
      return 'error'
    default:
      return f.sharing ? 'on' : 'off'
  }
}

/** The machine is shared but the line is down: the removal or the sync waits at the line. */
export function isOffline(f: Federation): boolean {
  return f.link.state === 'offline'
}

/** Signed out while sharing was on: A8f ("Sign in again") rather than A8b. */
export function wasSharing(f: Federation): boolean {
  return f.sharing || f.projects.some((p) => p.shared)
}

/** How often an open Sharing view asks the iii-cloud worker again whether this machine is still
 *  signed in. The worker asks iii cloud when its status is read, at most once per keep-alive (30 s). */
export const CLOUD_RECHECK_MS = 30_000

/** Calls `refresh` every `every` ms while `visible()`; returns the stop. A device removed in iii
 *  cloud then shows while the view is open, not only the next time it opens. */
export function recheckWhileVisible(refresh: () => void, visible: () => boolean, every = CLOUD_RECHECK_MS): () => void {
  const timer = setInterval(() => {
    if (visible()) refresh()
  }, every)
  return () => clearInterval(timer)
}

export function canTurnOn(chosen: ReadonlySet<string>): { ok: boolean; why: string | null } {
  return chosen.size > 0 ? { ok: true, why: null } : { ok: false, why: 'Choose at least one project.' }
}

export const REMOTE_MODES = [
  { value: 'off', label: 'Off', effect: 'iii cloud can see this machine but cannot ask it for anything.' },
  { value: 'respond', label: 'Approvals', effect: 'iii cloud can approve or deny what is waiting for you here.' },
  { value: 'respond_and_control', label: 'Approvals and control', effect: 'iii cloud can also stop, pause or resume work, after the same preview you get.' },
] as const

export const WORK_KINDS = [
  { kind: 'agent.session', label: 'Agent sessions', danger: false },
  { kind: 'workflow.run', label: 'Workflow runs', danger: false },
  { kind: 'shell.job', label: 'Shell commands', danger: true },
] as const

export const GRANT_EFFECT = {
  accept_work: 'iii cloud can send work of the kinds you tick, for shared projects only, through this machine\u2019s own policies.',
  fleet_budgets: 'Budgets you set in iii cloud for all your machines apply here too, and this machine\u2019s usage counts toward them. They only tighten.',
  history_sync: 'History crosses with types, states and who did what; names go sealed. It starts from the moment you turn it on.',
} as const

export function toggleKind(kinds: readonly string[], kind: string): string[] {
  return kinds.includes(kind) ? kinds.filter((k) => k !== kind) : [...kinds, kind]
}

/**
 * The kinds after a tick, built on what the person already ticked and the
 * machine has not saved yet (`wanted`), so a quick second tick keeps the first.
 */
export function pickKind(wanted: readonly string[] | null, saved: readonly string[], kind: string): string[] {
  return toggleKind(wanted ?? saved, kind)
}

/** What a tick saves: the kinds ticked, or, with all of them on, every kind, as when sharing was turned on. */
export function kindsChange(kinds: string[]): FederationChange {
  return { accept_work: WORK_KINDS.every((k) => kinds.includes(k.kind)) ? { all: true } : { kinds } }
}

/** The machine saved what the person ticked: the screen can follow it again. */
export function kindsSettled(wanted: readonly string[], saved: readonly string[]): boolean {
  return wanted.length === saved.length && wanted.every((k) => saved.includes(k))
}

/** Ticking Shell commands asks first (A8g). */
export function needsDanger(kind: string, kinds: readonly string[]): boolean {
  return kind === 'shell.job' && !kinds.includes(kind)
}

const REFUSALS: Record<string, string> = {
  grant_off: 'Grant off',
  kind_not_allowed: 'Kind not allowed',
  project_not_shared: 'Project not shared',
  expired: 'Expired',
  cannot_open: "Couldn't open it",
  invalid_input: 'Invalid input',
  over_budget: 'Over a budget',
  busy: 'Busy',
}

/** One short reason for a refused request or offer. */
export function refusalWord(reason: string | null | undefined): string {
  if (!reason) return 'Refused'
  return REFUSALS[reason] ?? reason.replace(/_/g, ' ').replace(/^./, (c) => c.toUpperCase())
}

/** "Sharing 2 projects · remote commands off". */
export function grantsLine(f: Federation): string {
  const n = f.projects.filter((p) => p.shared).length
  const mode = f.remote_commands === 'off' ? 'off' : f.remote_commands === 'respond' ? 'approvals only' : 'on'
  return `Sharing ${n} ${n === 1 ? 'project' : 'projects'} \u00b7 remote commands ${mode}`
}

export const BUDGET_KIND: Record<string, string> = {
  daily_cost_usd: 'Daily agent cost',
  max_concurrent_agents: 'Agents at once',
}

/** One budget as a sentence: "$5.00 a day" or "3 agents at once". */
export function budgetLimit(kind: string, limit: number): string {
  return kind === 'daily_cost_usd' ? `$${limit.toFixed(2)} a day` : `${limit} ${limit === 1 ? 'agent' : 'agents'} at once`
}

export function pendingWords(pending: readonly string[]): string[] {
  return pending.map((p) => (p === 'machine_removal' ? 'Removing what was sent' : p === 'history_deletion' ? 'Deleting synced history' : p))
}

/** How old the limits from iii cloud are; null when none arrived. */
export function allowanceAgeMs(allowance: Federation['fleet_allowance'], now: number): number | null {
  const at = allowance?.received_at ?? allowance?.at
  // Seconds or milliseconds since the epoch, or a timestamp.
  const ms = typeof at === 'number' ? (at < 1e11 ? at * 1000 : at) : typeof at === 'string' ? Date.parse(at) : Number.NaN
  return Number.isNaN(ms) ? null : Math.max(0, now - ms)
}

/** Limits older than this are out of date: the machine falls back to its own. */
export const STALE_ALLOWANCE_MS = 15 * 60 * 1000

export function allowanceState(f: Federation, now: number): 'off' | 'none' | 'fresh' | 'stale' {
  if (!f.fleet_budgets) return 'off'
  if (!f.fleet_allowance) return 'none'
  const age = allowanceAgeMs(f.fleet_allowance, now)
  if (age == null) return 'fresh'
  return age > STALE_ALLOWANCE_MS ? 'stale' : 'fresh'
}

/** The sign-in drawing: waiting for the code, expired, failed. */
export function signInState(connection: CloudConnection | null, now: number, failed: string | null): 'idle' | 'waiting' | 'expired' | 'failed' {
  if (failed) return 'failed'
  if (connection?.status === 'waiting' && connection.device) {
    return Date.parse(connection.device.expires_at) <= now ? 'expired' : 'waiting'
  }
  if (connection?.error) return 'failed'
  return 'idle'
}

/** What "Turn on sharing" sends: the chosen projects, the name, nothing else. */
export function turnOnChange(chosen: ReadonlySet<string>, all: readonly { id: string }[], name: string): FederationChange {
  return {
    sharing: true,
    machine_name: name.trim() || undefined,
    projects: Object.fromEntries(all.map((p) => [p.id, chosen.has(p.id)])),
    // Defaults of turning sharing on: iii cloud may act, send work of every kind and chat. Each can be switched off after.
    // The machine allows every kind of work by itself, whether or not what starts it is connected now (D-263).
    remote_commands: 'respond_and_control',
    chat: true,
  }
}

const KIND_WORD: Record<string, string> = {
  'attention.respond': 'Answered an approval',
  'commands.preview': 'Previewed a command',
  'commands.execute': 'Ran a command',
  'work.offer': 'Offered work',
}

export interface RequestRow {
  id: string
  tone: 'ok' | 'warn' | 'alert'
  token: string
  kind: string
  text: string | null
  detail: string | null
  activityId: string | null
  at: number | null
  by: string | null
}

/** One audit row from iii cloud as the log draws it. */
export function requestRow(r: RemoteRequest): RequestRow {
  const refused = r.result === 'refused'
  const failed = r.result === 'failed'
  return {
    id: r.command_id,
    tone: refused ? 'warn' : failed ? 'alert' : 'ok',
    token: refused ? 'Refused' : failed ? 'Failed' : 'Accepted',
    kind: KIND_WORD[r.kind] ?? r.kind.replace(/[._]/g, ' '),
    text: r.text?.trim() || (refused || failed ? refusalWord(r.reason) : null),
    detail: r.detail?.trim() || null,
    activityId: r.activity_id,
    at: r.finished_at ?? r.received_at ?? r.issued_at,
    by: r.issued_by,
  }
}

/** The offers log keeps only work offers. */
export function onlyOffers(rows: readonly RemoteRequest[]): RemoteRequest[] {
  return rows.filter((r) => r.kind === 'work.offer')
}

type Crossing = { label?: string; project_id?: string | null; observed_state?: string }

const ENDED = new Set(['stopped', 'completed', 'failed'])

/** What crosses the line first: running work, then what ended, in the order iii cloud sent them. */
export function crossingRows<T extends Crossing>(activities: readonly T[], n: number): T[] {
  const ended = (a: T) => (ENDED.has(a.observed_state ?? '') ? 1 : 0)
  return [...activities].sort((a, b) => ended(a) - ended(b)).slice(0, n)
}

/** A crossing row as iii cloud receives it: its kind, project and state, without the parts it lacks. */
export function crossingText(x: Crossing, projects: readonly SharedProjectRow[]): string {
  return [x.label || 'Activity', projects.find((p) => p.id === x.project_id)?.name, x.observed_state].filter(Boolean).join(' · ')
}

// --- what leaves, said by row (ARCHITECTURE-empresa 6.8) ----------------------------------------

/** What iii cloud holds without being able to read it, or never gets. Clear text of these is in no answer to it. */
export const NEVER_READS = ['Commands and arguments', 'URLs', 'Paths', 'Prompts', 'Code', 'Logs', "Senders' addresses and numbers"]

export interface SharedProjectRow {
  id?: string
  name?: string
  /** The iii cloud projects it is linked to, by id. */
  cloud?: string[]
}

export interface LeavesRow {
  term: string
  /** What is in the view now. */
  lines: string[]
  /** What the part is made of. */
  note?: string
}

const ENCRYPTED = 'encrypted, only for your browsers'

/** The view, a row per part: what goes in the clear, what goes encrypted, and what is never sent. */
export function leavesRows(view: { machine: Record<string, unknown>; projects: readonly SharedProjectRow[]; activities: readonly (Crossing & { health?: string | null })[]; attention: readonly unknown[] }, f: Federation): LeavesRow[] {
  const linked = view.projects.filter((p) => p.cloud?.length)
  const items = view.attention.length
  return [
    { term: 'Machine', lines: [String(view.machine.name ?? f.machine_name)], note: 'Its system, the versions of iii and of the control plane, and the CPU and memory in use.' },
    { term: 'Projects', lines: [view.projects.map((p) => p.name).join(' · ') || 'None'], note: 'How much work each one has, and what it spent today and this month.' },
    {
      term: 'Projects in iii cloud',
      lines: linked.map((p) => `${p.name}: ${p.cloud?.join(', ')}`),
      note: 'Which iii cloud project each project is linked to (its id only). The repository, branch and commits go encrypted, only for your browsers.',
    },
    {
      term: 'Activities',
      lines: view.activities.length === 0 ? ['None running'] : view.activities.map((a) => [crossingText(a, view.projects), a.health].filter(Boolean).join(' · ')),
      note: 'With the id, the times, the CPU and the memory of each one, and where it was started from.',
    },
    { term: 'Needs you', lines: [items === 0 ? 'Nothing' : `${items} ${items === 1 ? 'item' : 'items'}`], note: `The kind of each one, and the function an approval is for. What it would do and delete, which may be a command or a path${f.chat ? ', why the agent asks, and a question with its options' : ''}: ${ENCRYPTED}.` },
    { term: 'Decisions', lines: [], note: `The last 50 answers given for you: what each one was about, ${f.chat ? 'what was answered, ' : ''}when and from where: ${ENCRYPTED}.` },
    { term: 'Channels', lines: [], note: `Which ones call you, where each one sends and whether the last one arrived: ${ENCRYPTED}.` },
    { term: 'Names of the work', lines: [], note: `What each one is called, ${f.chat ? 'the last sentence of an agent that ended, ' : ''}the step that failed and which work made which commit: ${ENCRYPTED}.` },
    { term: 'Fixes', lines: [], note: `The files each one changed and what tested them${f.chat ? ", with the agent's words" : ''}: ${ENCRYPTED}.` },
    { term: 'Messages', lines: [], note: `Who, text, context and brief: ${ENCRYPTED}.` },
    { term: 'Conversations', lines: f.chat ? [] : ['Off'], note: f.chat ? 'The ones you open in iii cloud, with what an approval or a question asks: encrypted, only for that browser.' : undefined },
    { term: 'History', lines: [f.history_sync ? 'On' : 'Off'], note: f.history_sync ? 'The states and the commands of the shared work, since you turned it on.' : undefined },
    { term: 'Grants', lines: [grantsLine(f)] },
    { term: 'Never sent', lines: [], note: 'The folder of a project, the code a commit changes, the output of a command and log lines. An agent may quote them in a conversation, which goes encrypted.' },
  ]
}

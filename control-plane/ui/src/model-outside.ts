/**
 * What runs outside iii (design/mensagens.md §5, ARCHITECTURE-empresa 4.1 and A29), free of React: which rows are
 * outside, where each one sits, how it is labelled and what it offers. Outside iii is a source, never an error.
 * Attributes the list does not carry are read as absent.
 */

import type { ExtensionIii } from '@iii-dev/console-ui'
import { executePreview, isStale, requestPreview } from './api'
import { failedResults, outcomeOf } from './model'
import type { ActivitySummary, Command } from './types'

export type OutsideKind = 'agent' | 'port' | 'process' | 'container'

function attr(a: Pick<ActivitySummary, 'attributes'>, key: string): unknown {
  return a.attributes?.[key]
}

const text = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : null)

/** A Claude Code or Codex found by its process, not in a tmux pane (`where: "outside"`). */
export function isOutsideAgent(a: Pick<ActivitySummary, 'kind' | 'attributes'>): boolean {
  return a.kind === 'terminal.agent' && attr(a, 'where') === 'outside'
}

export function outsideKind(a: Pick<ActivitySummary, 'kind' | 'attributes' | 'management'>): OutsideKind | null {
  if (isOutsideAgent(a)) return 'agent'
  if (a.kind === 'container') return 'container'
  if (a.kind === 'process.outside') return 'process'
  if (a.kind === 'process.listener') return 'port'
  return null
}

export function isOutside(a: Pick<ActivitySummary, 'kind' | 'attributes' | 'management'>): boolean {
  return outsideKind(a) != null
}

/** The rows of the dashed Outside iii part: ports no project holds, heavy processes and containers. Agents stay with the agents. */
export function inOutsidePart(a: Pick<ActivitySummary, 'kind' | 'attributes' | 'management' | 'project_id'>): boolean {
  const k = outsideKind(a)
  if (k === 'agent' || k == null) return false
  return k === 'port' ? a.project_id == null : true
}

export interface OutsideParts {
  ports: ActivitySummary[]
  heavy: ActivitySummary[]
  containers: { project: string | null; rows: ActivitySummary[] }[]
  cpu: number | null
  rss: number | null
}

const sumOf = (rows: readonly ActivitySummary[], pick: (a: ActivitySummary) => number | null): number | null => {
  const v = rows.map(pick).filter((n): n is number => n != null)
  return v.length ? v.reduce((n, x) => n + x, 0) : null
}

export function composeProject(a: Pick<ActivitySummary, 'attributes'>): string | null {
  return text(attr(a, 'compose_project'))
}

/** Ports first, then the heavy processes, then the containers grouped by Docker compose project. */
export function outsideParts(active: readonly ActivitySummary[]): OutsideParts {
  const rows = active.filter(inOutsidePart)
  const containers = new Map<string, ActivitySummary[]>()
  for (const c of rows.filter((r) => r.kind === 'container')) {
    const key = composeProject(c) ?? ''
    containers.set(key, [...(containers.get(key) ?? []), c])
  }
  const groups = [...containers.entries()]
    .map(([k, list]) => ({ project: k === '' ? null : k, rows: list }))
    .sort((a, b) => (a.project == null ? 1 : 0) - (b.project == null ? 1 : 0) || (a.project ?? '').localeCompare(b.project ?? ''))
  return {
    ports: rows.filter((r) => r.kind === 'process.listener').sort((a, b) => (a.ports?.[0] ?? 0) - (b.ports?.[0] ?? 0)),
    heavy: rows.filter((r) => r.kind === 'process.outside').sort((a, b) => (b.cpu_percent ?? 0) - (a.cpu_percent ?? 0)),
    containers: groups,
    cpu: sumOf(rows, (r) => r.cpu_percent),
    rss: sumOf(rows, (r) => r.rss_bytes),
  }
}

export function outsideCount(active: readonly ActivitySummary[]): number {
  return active.filter(isOutside).length
}

/** "Program name n% CPU · x.x GiB" for the folded line of heavy processes: the heaviest one. */
export function heaviest(rows: readonly ActivitySummary[]): ActivitySummary | null {
  return [...rows].sort((a, b) => (b.cpu_percent ?? 0) - (a.cpu_percent ?? 0))[0] ?? null
}

// --- labels ----------------------------------------------------------------------------------

/** The bold name and the faint rest of an outside row: "Program name" and "(command)", or "container-name" and `image:tag`. */
export function outsideTitle(a: ActivitySummary): { title: string; sub: string | null; mono: boolean } {
  const k = outsideKind(a)
  if (k === 'container') return { title: a.name, sub: text(attr(a, 'image')), mono: true }
  if (k === 'port') {
    const name = text(attr(a, 'name')) ?? a.name.split(' · ')[0] ?? a.name
    return { title: name, sub: null, mono: false }
  }
  if (k === 'process') return { title: text(attr(a, 'name')) ?? a.name, sub: null, mono: false }
  return { title: a.name, sub: null, mono: false }
}

/** The status of an outside row: Unknown, Listening, Running, Exited, and for an agent "· outside tmux". */
export function outsideStatus(a: ActivitySummary, waits: boolean): { word: string; detail: string | null; tone: 'accent' | 'warn' | 'ghost' | 'ink'; pulse: boolean } {
  const k = outsideKind(a)
  // Nobody can see it now: the last thing its attributes said is not what it is doing.
  if (a.observed_state === 'unknown') return { word: 'Unknown', detail: k === 'agent' ? 'outside tmux' : null, tone: 'ghost', pulse: false }
  if (k === 'port') return { word: 'Listening', detail: null, tone: 'accent', pulse: false }
  if (k === 'container') {
    const state = (text(attr(a, 'state')) ?? (a.observed_state === 'stopped' ? 'exited' : 'running')).toLowerCase()
    if (['exited', 'dead', 'created'].includes(state) || a.observed_state === 'stopped') return { word: 'Exited', detail: null, tone: 'ghost', pulse: false }
    if (state === 'paused') return { word: 'Paused', detail: null, tone: 'warn', pulse: false }
    if (state === 'restarting') return { word: 'Restarting', detail: null, tone: 'ink', pulse: false }
    return { word: 'Running', detail: null, tone: 'accent', pulse: false }
  }
  if (k === 'agent') {
    const waiting = waits || a.observed_state === 'waiting' || a.reason === 'waiting_in_terminal'
    return { word: waiting ? 'Waits for you' : 'Running', detail: 'outside tmux', tone: waiting ? 'warn' : 'accent', pulse: waiting }
  }
  return { word: 'Running', detail: null, tone: 'accent', pulse: false }
}

/** The "Started by" cell: Outside iii, or Docker for a container. */
export function outsideStartedBy(a: ActivitySummary): { glyph: 'outside' | 'docker'; word: string; narrow: string } | null {
  const k = outsideKind(a)
  if (k == null) return null
  return k === 'container' ? { glyph: 'docker', word: 'Docker', narrow: 'by Docker' } : { glyph: 'outside', word: 'Outside iii', narrow: 'by Outside iii' }
}

export interface OutsideAction {
  id: 'open_terminal' | 'open_port' | 'stop' | 'restart'
  label: string
}

/** The quick buttons of an outside row: Stop, never a restart of a program iii cannot restart; containers restart. */
export function outsideActions(a: ActivitySummary): OutsideAction[] {
  const k = outsideKind(a)
  const caps = a.capabilities
  const out: OutsideAction[] = []
  if (k === 'agent' && caps.includes('open')) out.push({ id: 'open_terminal', label: 'Open in terminal' })
  if (k === 'port' && a.ports?.[0] != null) out.push({ id: 'open_port', label: 'Open port' })
  const exited = k === 'container' && outsideStatus(a, false).word === 'Exited'
  if (k === 'container' && caps.includes('restart')) out.push({ id: 'restart', label: 'Restart' })
  if (!exited && caps.includes('stop')) out.push({ id: 'stop', label: 'Stop' })
  return out
}

// --- the stop question (5.6) ------------------------------------------------------------------

/** "Stop Program name?" and what it ends and frees. It informs; it never blocks. */
export function stopQuestion(a: ActivitySummary, pid: number | null): { headline: string; detail: string } {
  const k = outsideKind(a)
  const { title } = outsideTitle(a)
  const port = a.ports?.[0]
  if (k === 'container') return { headline: `Stop ${title}?`, detail: 'Docker keeps the container; Restart brings it back.' }
  if (k === 'agent') return { headline: `Stop ${title}?`, detail: `iii didn't start it. Stopping ends ${title}. Its conversation stays where it runs.` }
  const ends = pid != null ? `process ${pid}` : 'the process'
  return { headline: `Stop ${title}?`, detail: `iii didn't start it. Stopping ends ${ends}${port != null ? ` and frees :${port}` : ''}. Whatever it was doing stops too.` }
}

/** The failure of a stop: what happened and the next step. */
export function stopFailure(name: string, reason: string | null | undefined): { headline: string; detail: string } {
  const r = (reason ?? '').toLowerCase()
  if (r.includes('permission')) return { headline: `Couldn't stop ${name}`, detail: 'It belongs to another user of this machine. Stop it from a terminal with their rights.' }
  if (r.includes('not_running') || r.includes('not running')) return { headline: `${name} had already ended`, detail: 'Nothing was left to stop. It leaves the list on the next look.' }
  if (r.includes('identity')) return { headline: `Couldn't stop ${name}`, detail: 'The process changed since iii looked. Look again, then stop it.' }
  return { headline: `Couldn't stop ${name}`, detail: 'It is still running. Try again, or stop it from a terminal.' }
}

export type StopOutcome = { ok: true } | { ok: false; headline: string; detail: string }

/**
 * Stop through the control plane's own stop: a preview, then its execution, which ends the process by its
 * identity. A stale answer means the row changed while the person decided; a command that completed or is still
 * working stopped it. Errors of the calls themselves are the caller's.
 */
export async function stopOutside(iii: ExtensionIii, activity: ActivitySummary, key: string): Promise<StopOutcome> {
  const name = outsideTitle(activity).title
  const preview = await requestPreview(iii, 'stop', { activity_id: activity.id }, false)
  const answer = await executePreview(iii, preview.preview_id, key)
  if (isStale(answer)) return { ok: false, headline: `Couldn't stop ${name}`, detail: 'It changed while you decided. Look at it again, then stop it.' }
  const command: Command = answer
  const outcome = outcomeOf(command)
  if (outcome === 'completed' || outcome === 'working') return { ok: true }
  const failed = failedResults(command)[0]
  return { ok: false, ...stopFailure(name, failed?.reason ?? command.status) }
}

/** The sentence for an agent outside tmux in Needs you: what to do. */
export function outsideWaitText(who: string, canOpen: boolean): string {
  return canOpen ? `waits for you in another terminal, outside tmux · answer it there` : `waits for you in another terminal, outside tmux · answer it there, iii can't type into it`
}

export const OUTSIDE_WORD = 'Outside iii'
export const OUTSIDE_SUB = "Programs on this machine that iii didn't start"

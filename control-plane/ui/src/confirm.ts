/**
 * Before something runs, pauses or stops (review 2.3): one line in the row when it touches one thing, the panel
 * when it touches more. A stop is shown in two steps: what the loaded tree already says, then the control plane's
 * preview, which is the only one that can run.
 */

import { nameIn, rowKindIn, type RowKind } from './model-work'
import { isOutside } from './model-outside'
import { managedByIii, type PreviewState } from './model'
import type { ActivitySummary, Preview, PreviewItem, PreviewRequest } from './types'

const TERMINAL = new Set(['completed', 'stopped', 'failed'])

/** What takes something away from whoever uses it. */
export const stopsWork = (action: string): boolean => action === 'stop' || action === 'close'

// --- step 1: from the tree --------------------------------------------------------------------------

export interface Found {
  /** It goes with the target and nothing uses it. */
  stop: ActivitySummary[]
  /** Something uses it: only the preview says whether it is kept or who loses it. */
  checking: ActivitySummary[]
}

/** What the action finds in the loaded tree. An estimate: nothing runs from it. */
export function foundFor(request: PreviewRequest, active: readonly ActivitySummary[], unused: ReadonlySet<string>): Found {
  const { target, action } = request
  const starts = target.activity_id
    ? [target.activity_id]
    : target.project_id
      ? active.filter((a) => a.project_id === target.project_id).map((a) => a.id)
      : target.selector === 'unused'
        ? [...unused]
        : []
  const children = new Map<string, string[]>()
  for (const a of active) if (a.parent_id) children.set(a.parent_id, [...(children.get(a.parent_id) ?? []), a.id])
  const ids = new Set<string>()
  const add = (id: string) => {
    if (ids.has(id)) return
    ids.add(id)
    for (const c of children.get(id) ?? []) add(c)
  }
  for (const id of starts) add(id)
  const takes = (a: ActivitySummary) => a.capabilities.includes(action) || (action === 'stop' && a.capabilities.includes('close'))
  const rows = active.filter((a) => ids.has(a.id) && !TERMINAL.has(a.observed_state) && takes(a) && (managedByIii(a) || isOutside(a)))
  const used = (a: ActivitySummary) => stopsWork(action) && (a.used_by_count ?? 0) > 0
  return { stop: rows.filter((a) => !used(a)), checking: rows.filter(used) }
}

/** One line where the click was, or the panel. A line turns into the panel when the preview brings more. */
export function placeFor(request: PreviewRequest, state: PreviewState, found: Found): 'line' | 'panel' {
  if (!request.from || !request.target.activity_id) return 'panel'
  if (!stopsWork(request.action)) return 'line'
  if (found.stop.length + found.checking.length > 1 || found.checking.length > 0) return 'panel'
  const preview = 'preview' in state ? state.preview : null
  return !preview || (preview.will_apply.length <= 1 && preview.impacted.length === 0 && preview.kept_shared.length === 0) ? 'line' : 'panel'
}

// --- the marks on the tree ---------------------------------------------------------------------------

export interface Mark {
  /** `check`: something uses it. `look`: it uses something being checked, and keeps its own status. */
  effect: 'stop' | 'keep' | 'aff' | 'check' | 'look'
  text: string | null
}

const cap = (word: string) => word.charAt(0).toUpperCase() + word.slice(1)

/** The port one row loses: the one it uses and something that stops holds. */
export function portLost(id: string, preview: Pick<Preview, 'will_apply'>, byId: ReadonlyMap<string, ActivitySummary>): number | null {
  const held = new Set(preview.will_apply.flatMap((i) => byId.get(i.activity_id)?.ports ?? []))
  return (byId.get(id)?.uses_ports ?? []).find((p) => held.has(p)) ?? null
}

export function marksFor(request: PreviewRequest, state: PreviewState, found: Found, byId: ReadonlyMap<string, ActivitySummary>): Map<string, Mark> | null {
  const marks = new Map<string, Mark>()
  const will = `Will ${request.action}`
  if (state.phase === 'loading') {
    const ports = new Set(found.checking.flatMap((a) => a.ports ?? []))
    for (const a of byId.values()) if ((a.uses_ports ?? []).some((p) => ports.has(p))) marks.set(a.id, { effect: 'look', text: null })
    for (const a of found.checking) marks.set(a.id, { effect: 'check', text: 'Checking who uses it' })
    for (const a of found.stop) marks.set(a.id, { effect: 'stop', text: will })
  } else if (state.phase === 'ready' || state.phase === 'running') {
    for (const i of state.preview.impacted) {
      const port = portLost(i.activity_id, state.preview, byId)
      marks.set(i.activity_id, { effect: 'aff', text: port != null ? `Loses :${port}` : 'Loses what it uses' })
    }
    for (const i of state.preview.kept_shared) marks.set(i.activity_id, { effect: 'keep', text: 'Kept · shared' })
    for (const i of state.preview.will_apply) marks.set(i.activity_id, { effect: 'stop', text: will })
  }
  return marks.size > 0 ? marks : null
}

// --- the panel ------------------------------------------------------------------------------------------

export interface Group {
  key: string
  effect: 'stop' | 'aff' | 'keep' | 'skip'
  n: number
  word: string
  /** The port a group loses, drawn as a port. */
  port: number | null
  items: { id: string; name: string; kind: RowKind; note: string | null; port: number | null }[]
}

/** The groups of the panel, only those that are not empty, each name once. */
export function groupsFor(preview: Preview, action: string, byId: ReadonlyMap<string, ActivitySummary>, projectName: (id: string | null) => string | null): Group[] {
  const seen = new Set<string>()
  const once = (items: readonly PreviewItem[]) => items.filter((i) => !seen.has(i.activity_id) && seen.add(i.activity_id))
  const item = (i: PreviewItem, note: string | null, port: number | null = null) => {
    const a = byId.get(i.activity_id)
    return { id: i.activity_id, name: a ? nameIn(a, byId) : i.name || i.label || 'Activity', kind: a ? rowKindIn(a, byId) : ('other' as RowKind), note, port }
  }
  const stopping = (i: PreviewItem) => {
    const row = item(i, null, byId.get(i.activity_id)?.ports?.[0] ?? null)
    return deletesItem(i, action, row.kind) ? { ...row, note: "won't run again" } : row
  }
  const project = (i: PreviewItem) => projectName(byId.get(i.activity_id)?.project_id ?? null)
  const stops = once(preview.will_apply)
  const lost = new Map<number | null, PreviewItem[]>()
  for (const i of once(preview.impacted)) {
    const port = portLost(i.activity_id, preview, byId)
    lost.set(port, [...(lost.get(port) ?? []), i])
  }
  const kept = once(preview.kept_shared)
  const skipped = once(preview.skipped.filter((i) => i.why !== 'terminal'))
  const groups: Group[] = [
    { key: 'stop', effect: 'stop', n: stops.length, word: `will ${action}`, port: null, items: stops.map(stopping) },
    ...[...lost].map(([port, items]): Group => ({ key: `lost:${port}`, effect: 'aff', n: items.length, word: port != null ? (items.length === 1 ? 'loses' : 'lose') : `${items.length === 1 ? 'loses' : 'lose'} what ${items.length === 1 ? 'it uses' : 'they use'}`, port, items: items.map((i) => item(i, project(i))) })),
    { key: 'keep', effect: 'keep', n: kept.length, word: 'kept, other work uses it', port: null, items: kept.map((i) => item(i, project(i))) },
    { key: 'skip', effect: 'skip', n: skipped.length, word: 'skipped', port: null, items: skipped.map((i) => item(i, SKIPPED[i.why ?? ''] ?? null)) },
  ]
  return groups.filter((g) => g.n > 0)
}

/** The Stop of a saved schedule deletes it (the machine says `deleted`; an older one does not). */
export function deletesItem(item: Pick<PreviewItem, 'effect'>, action: string, kind: RowKind): boolean {
  return item.effect != null ? item.effect === 'deleted' : action === 'stop' && kind === 'schedule'
}

const SKIPPED: Record<string, string> = {
  observed: 'only watched',
  no_capability: "can't do this",
  not_adoptable: 'its worker left',
  not_observed: 'already managed',
}

/** The bar: one block per thing, or by weight past `max` of them. */
export function extentOf(groups: readonly Pick<Group, 'effect' | 'n'>[], max = 24): { effect: Group['effect']; weight: number }[] {
  const drawn = groups.filter((g) => g.effect !== 'skip')
  const total = drawn.reduce((n, g) => n + g.n, 0)
  if (total > max) return drawn.map((g) => ({ effect: g.effect, weight: g.n }))
  return drawn.flatMap((g) => Array.from({ length: g.n }, () => ({ effect: g.effect, weight: 1 })))
}

// --- the line ----------------------------------------------------------------------------------------------

/** What the line says beside its question. `inside` is how many more things go with it. */
export function lineNote(action: string, kind: RowKind, inside: number): string {
  const more = inside > 0 ? `, with ${inside} more inside it` : ''
  if (kind === 'schedule') return { pause: "It won't run until you resume it", resume: 'Runs on its schedule again', stop: "Deletes it: it won't run again" }[action] ?? 'Starts a run now'
  switch (action) {
    case 'run':
      return 'Starts a run now'
    case 'pause':
      return `It keeps its place${more}`
    case 'resume':
      return `Goes on from where it was${more}`
    case 'restart':
      return `Starts again from the beginning${more}`
    case 'adopt':
      return 'You can stop it from here after this'
    default:
      return 'Nothing uses it'
  }
}

export function lineTitle(action: string, name: string): string {
  return action === 'run' ? `Run ${name} now?` : `${cap(action)} ${name}?`
}

const PAST: Record<string, string> = { stop: 'Stopped', close: 'Closed', pause: 'Paused', resume: 'Resumed', restart: 'Restarted', run: 'Started', adopt: 'Adopted', remove: 'Removed' }

/** "Stopped 4", or the name of the one thing; and who lost what. */
export function doneWords(action: string, preview: Preview, byId: ReadonlyMap<string, ActivitySummary>): { headline: string; detail: string | null } {
  const one = preview.will_apply.length === 1 ? preview.will_apply[0] : null
  const known = one && byId.get(one.activity_id)
  const lost = preview.impacted[0]
  const loser = lost && byId.get(lost.activity_id)
  const port = lost ? portLost(lost.activity_id, preview, byId) : null
  const more = preview.impacted.length - 1
  return {
    headline: `${PAST[action] ?? 'Done'} ${one ? (known ? nameIn(known, byId) : one.name) : preview.will_apply.length}`,
    detail: lost ? `${loser ? nameIn(loser, byId) : lost.name}${more > 0 ? ` and ${more} more` : ''} lost ${port != null ? `:${port}` : 'what it used'}` : null,
  }
}

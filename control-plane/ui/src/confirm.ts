/**
 * Before something runs, pauses or stops (review 2.3): one line in the row when it touches one thing, the panel
 * when it touches more. A stop is shown in two steps: what the loaded tree already says, then the control plane's
 * preview, which is the only one that can run.
 */

import { nameIn, rowKindIn, rowKindOf, type RowKind } from './model-work'
import { isOutside } from './model-outside'
import { failedResults, leftOf, managedByIii, type PreviewState, whyWords } from './model'
import type { ActivitySummary, Command, Preview, PreviewItem, PreviewRequest } from './types'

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
  if (!preview) return 'line'
  // Alone in the line is only what was asked for: what ends with it, or goes on without it, is named in the panel.
  const alone = leftOf(preview).every((i) => i.activity_id === request.target.activity_id)
  return preview.will_apply.length <= 1 && preview.impacted.length === 0 && preview.kept_shared.length === 0 && !preview.stops_with?.length && alone ? 'line' : 'panel'
}

// --- the marks on the tree ---------------------------------------------------------------------------

export interface Mark {
  /** `left`: the action can't reach it. `check`: something uses it. `look`: it uses something being checked, and keeps its own status. */
  effect: 'stop' | 'keep' | 'left' | 'aff' | 'check' | 'look'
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
    if (stopsWork(request.action)) for (const i of leftOf(state.preview)) marks.set(i.activity_id, { effect: 'left', text: `Won't ${request.action}` })
    for (const { a } of underKept(state.preview, byId)) marks.set(a.id, { effect: 'keep', text: 'Kept' })
    for (const i of state.preview.kept_shared) marks.set(i.activity_id, { effect: 'keep', text: 'Kept · shared' })
    for (const i of [...(state.preview.stops_with ?? []), ...state.preview.will_apply]) marks.set(i.activity_id, { effect: 'stop', text: will })
  }
  return marks.size > 0 ? marks : null
}

// --- the panel ------------------------------------------------------------------------------------------

/** What is under something that is kept: the control plane leaves it alone too, and doesn't list it. */
function underKept(preview: Preview, byId: ReadonlyMap<string, ActivitySummary>): { a: ActivitySummary; of: PreviewItem }[] {
  const kept = new Map(preview.kept_shared.map((i) => [i.activity_id, i]))
  if (kept.size === 0) return []
  const listed = new Set([...preview.will_apply, ...(preview.stops_with ?? []), ...preview.kept_shared, ...preview.skipped, ...preview.impacted].map((i) => i.activity_id))
  return [...byId.values()].flatMap((a) => {
    if (listed.has(a.id) || TERMINAL.has(a.observed_state)) return []
    const seen = new Set([a.id])
    for (let up = a.parent_id; up && !seen.has(up); up = byId.get(up)?.parent_id ?? null) {
      const of = kept.get(up)
      if (of) return [{ a, of }]
      seen.add(up)
    }
    return []
  })
}

/** What the second line of an item says: a few words, and the work they are about, each with its icon. */
export interface Under {
  text: string
  who: { id: string; name: string; kind: RowKind }[]
  /** How many more of them there are. */
  more: number
}

const WHO_SHOWN = 2

/** "used by loja-api and Tests", "used by loja-api, Tests and 3 more". */
export function underWords({ text, who, more }: Under): string {
  const names = who.map((w) => w.name)
  return [text, more > 0 ? `${names.join(', ')} and ${more} more` : names.join(' and ')].filter(Boolean).join(' ')
}

/** "A", "A and B", "A and 2 more": the names a line has room for. */
export function someOf(names: readonly string[]): string {
  return names.length > 2 ? `${names[0]} and ${names.length - 1} more` : names.join(' and ')
}

export interface Group {
  key: string
  effect: 'stop' | 'aff' | 'keep' | 'skip'
  n: number
  word: string
  /** The port a group loses, drawn as a port. */
  port: number | null
  items: { id: string; name: string; kind: RowKind; note: string | null; port: number | null; under?: Under | null; failed?: boolean }[]
}

/** The groups of the panel, only those that are not empty, each name once. */
export function groupsFor(preview: Preview, action: string, byId: ReadonlyMap<string, ActivitySummary>, projectName: (id: string | null) => string | null): Group[] {
  const seen = new Set<string>()
  const once = (items: readonly PreviewItem[]) => items.filter((i) => !seen.has(i.activity_id) && seen.add(i.activity_id))
  const item = (i: PreviewItem, note: string | null, port: number | null = null, under: Under | null = null) => {
    const a = byId.get(i.activity_id)
    // What left the tree is still drawn as what it was.
    return { id: i.activity_id, name: a ? nameIn(a, byId) : i.name || i.label || 'Activity', kind: a ? rowKindIn(a, byId) : rowKindOf({ kind: i.kind ?? '' } as ActivitySummary, null), note, port, under }
  }
  const words = (text: string): Under => ({ text, who: [], more: 0 })
  const known = (id: string | undefined, name: string | undefined, kind = '') => {
    const { name: called, kind: rk } = item({ activity_id: id ?? '', name: name ?? '', kind }, null)
    return { id: id ?? '', name: called, kind: rk }
  }
  const users = (i: PreviewItem): Under | null => {
    const { used_by: ids = [], used_by_names: names = [] } = i
    const who = ids.flatMap((id, n) => (byId.has(id) ? [known(id, undefined)] : names.length === ids.length ? [known(id, names[n])] : []))
    return who.length > 0 ? { text: 'used by', who: who.slice(0, WHO_SHOWN), more: ids.length - Math.min(who.length, WHO_SHOWN) } : null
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
  const too = once(preview.stops_with ?? [])
  const kept = once(preview.kept_shared).map((i) => {
    const under = users(i)
    return item(i, under ? null : project(i), null, under)
  })
  for (const { a, of } of underKept(preview, byId)) kept.push(item({ activity_id: a.id, name: a.name }, null, null, { text: 'with', who: [known(of.activity_id, of.name, of.kind)], more: 0 }))
  const skipped = once(leftOf(preview))
  const groups: Group[] = [
    { key: 'stop', effect: 'stop', n: stops.length, word: `will ${action}`, port: null, items: stops.map(stopping) },
    { key: 'too', effect: 'stop', n: too.length, word: too.length === 1 ? 'stops too' : 'stop too', port: null, items: too.map((i) => item(i, null, null, { text: 'with', who: [known(i.with, i.with_name)], more: 0 })) },
    ...[...lost].map(([port, items]): Group => ({ key: `lost:${port}`, effect: 'aff', n: items.length, word: port != null ? (items.length === 1 ? 'loses' : 'lose') : `${items.length === 1 ? 'loses' : 'lose'} what ${items.length === 1 ? 'it uses' : 'they use'}`, port, items: items.map((i) => item(i, project(i))) })),
    { key: 'keep', effect: 'keep', n: kept.length, word: kept.every((i) => i.under) ? 'kept' : 'kept, other work uses it', port: null, items: kept },
    { key: 'skip', effect: stopsWork(action) ? 'keep' : 'skip', n: skipped.length, word: stopsWork(action) ? `won't ${action}` : 'skipped', port: null, items: skipped.map((i) => item(i, null, null, words(whyWords(i.why, action)))) },
  ]
  return groups.filter((g) => g.n > 0)
}

/** All that an action ends, told to or along with something else: the one number of the button, the list and the result. */
export const endsOf = (preview: Pick<Preview, 'will_apply' | 'stops_with'>): PreviewItem[] => [...preview.will_apply, ...(preview.stops_with ?? [])]

type Ran = Pick<Command, 'status' | 'results' | 'action'>

/** What a command left as it was: what it was told to and didn't, with why, and what goes with that. */
function didntOf(preview: Preview, command: Ran, action: string): { item: PreviewItem; why: string | null }[] {
  const planned = new Map([...preview.will_apply, ...preview.skipped].map((i) => [i.activity_id, i]))
  const failed = failedResults(command, action)
  // Refused whole: nothing was told to stop, so all of it is still there.
  const all = failed.length === 0 && (command.status === 'failed' || command.status === 'refused')
  const told = all ? preview.will_apply.map((item) => ({ item, why: null })) : failed.map((f) => ({ item: planned.get(f.activity_id) ?? { activity_id: f.activity_id, name: f.name ?? '' }, why: f.reason }))
  const ids = new Set(told.map((t) => t.item.activity_id))
  // The step of a workflow that didn't stop goes on with it.
  return [...told, ...(preview.stops_with ?? []).filter((i) => i.with != null && ids.has(i.with)).map((item) => ({ item, why: null }))]
}

/** What is still there after a stop, each by name and with why: what didn't stop, first, then what the preview had said would stay. */
export function stillGroup(preview: Preview, command: Ran, action: string, byId: ReadonlyMap<string, ActivitySummary>, projectName: (id: string | null) => string | null): Group | null {
  const didnt = new Map(didntOf(preview, command, action).map((d) => [d.item.activity_id, d]))
  const left: Preview = {
    ...preview,
    will_apply: [...didnt.values()].filter((d) => d.item.with == null).map((d) => d.item),
    stops_with: [...didnt.values()].filter((d) => d.item.with != null).map((d) => d.item),
    impacted: [],
    skipped: preview.skipped.filter((i) => !didnt.has(i.activity_id)),
  }
  const items = groupsFor(left, action, byId, projectName).flatMap((g) =>
    g.items.map((i) => {
      const d = didnt.get(i.id)
      return d ? { ...i, failed: true, note: null, port: null, under: d.why ? { text: d.why, who: [], more: 0 } : i.under } : i
    }),
  )
  return items.length > 0 ? { key: 'still', effect: 'keep', n: items.length, word: 'still running', port: null, items } : null
}

/** "Stopped 1 · 2 didn't stop": the two make the number the button had. */
export function partWords(action: string, preview: Preview, command: Ran): string {
  const didnt = didntOf(preview, command, action).length || endsOf(preview).length
  const did = Math.max(0, endsOf(preview).length - didnt)
  return `${did > 0 ? `${PAST[action] ?? 'Done'} ${did} · ` : ''}${didnt} didn't ${action}`
}

/** The Stop of a saved schedule deletes it (the machine says `deleted`; an older one does not). */
export function deletesItem(item: Pick<PreviewItem, 'effect'>, action: string, kind: RowKind): boolean {
  return item.effect != null ? item.effect === 'deleted' : action === 'stop' && kind === 'schedule'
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

/** "Stopped 4 · deleted 1 schedule": what doesn't come back is said apart (D-189). `one` names the only thing. */
export function pastWords(action: string, all: readonly { effect?: string | null }[], one: string | null): string {
  const past = PAST[action] ?? 'Done'
  const gone = all.filter((i) => i.effect === 'deleted').length
  if (gone === 0) return `${past} ${one ?? all.length}`
  const schedules = `${gone} schedule${gone > 1 ? 's' : ''}`
  return gone === all.length ? `Deleted ${one ?? schedules}` : `${past} ${all.length - gone} · deleted ${schedules}`
}

/** "Stopped 4", or the name of the one thing; and who lost what. */
export function doneWords(action: string, preview: Preview, byId: ReadonlyMap<string, ActivitySummary>): { headline: string; detail: string | null } {
  const ended = endsOf(preview)
  const one = ended.length === 1 ? ended[0] : null
  const known = one && byId.get(one.activity_id)
  const lost = preview.impacted[0]
  const loser = lost && byId.get(lost.activity_id)
  const port = lost ? portLost(lost.activity_id, preview, byId) : null
  const more = preview.impacted.length - 1
  return {
    headline: pastWords(action, ended, one && (known ? nameIn(known, byId) : one.name)),
    detail: lost ? `${loser ? nameIn(loser, byId) : lost.name}${more > 0 ? ` and ${more} more` : ''} lost ${port != null ? `:${port}` : 'what it used'}` : null,
  }
}

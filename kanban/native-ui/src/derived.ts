/**
 * What several screens work out of the state, once for all of them: the
 * tickets that pass the filters, the stage of each column, what waits and
 * since when, and what a row looks up.
 */

import { createMemo, createRoot, type Hue } from '@iii-dev/native-ui'
import type { Summary } from './api'
import { allRows, subtaskStats } from './board'
import { opened } from './choices'
import { matches } from './filters'
import { faceHue, isShown, type Names, ordered, type Scene } from './look'
import type { RowContext } from './rows'
import { stagesOf } from './stages'
import {
  agents,
  complete,
  filtering,
  filters,
  lanes,
  matchContext,
  meta,
  projectOf,
  projects,
  releases,
  scope,
  signed,
} from './state'
import { asks, byTicket, forOthers, sending, waitsOf } from './waiting'

/** Whether a ticket passes the filters, worked out once per version of it: null while there are none. */
const judge = createRoot(() =>
  createMemo(() => {
    if (!filtering()) return null
    const f = filters()
    // The clock and this app's own writes only matter to a filter on when a ticket moved.
    const ctx = f.updated === 'any' ? { lastVisit: null, now: 0 } : matchContext()
    const seen = new WeakMap<Summary, boolean>()
    return (t: Summary) => {
      let passes = seen.get(t)
      if (passes === undefined) {
        passes = matches(t, f, ctx)
        seen.set(t, passes)
      }
      return passes
    }
  }),
)

/** The tickets each column shows: every one, or the ones that pass the filters. */
export const passing = createRoot(() =>
  createMemo(() => {
    const passes = judge()
    return new Map(lanes().map((l) => [l.id, passes ? l.rows.filter(passes) : l.rows]))
  }),
)

const all = createRoot(() => createMemo(() => allRows(lanes())))

export const asksOf = createRoot(() => createMemo(() => byTicket(asks())))
const others = createRoot(() => createMemo(() => forOthers(asks())))

/** The columns and what they stand for: the same object until the configuration is read again. */
const board = createRoot(() =>
  createMemo(() => {
    const m = meta()
    const columns = m?.columns ?? []
    return {
      columns,
      stages: stagesOf({ columns, done: m?.done ?? '', canceled: m?.canceled ?? null }),
      priorities: m?.priorities ?? [],
    }
  }),
)

const sameWaits = (a: ReadonlyMap<string, number>, b: ReadonlyMap<string, number>) =>
  a.size === b.size && [...a].every(([id, at]) => b.get(id) === at)

/** The same map until something starts or stops to wait. */
const waiting = createRoot(() => createMemo(() => waitsOf(all(), asksOf(), others()), new Map(), { equals: sameWaits }))

export const scene = createRoot(() => createMemo((): Scene => ({ ...board(), waits: waiting() })))

const shown = createRoot(() => createMemo(() => [...passing().values()].flat()))
/** Every ticket that passes the filters, in the board's order. */
export const shownRows = (): readonly Summary[] => shown()

/** What waits for the person, the newest question first. */
export const forYou = createRoot(() =>
  createMemo(() => {
    const { waits } = scene()
    if (!waits.size) return []
    return shown()
      .filter((t) => waits.has(t.id))
      .sort((a, b) => (waits.get(b.id) ?? 0) - (waits.get(a.id) ?? 0))
  }),
)

/**
 * What is open, in the order of what needs the person: what the arrows of a
 * ticket go through. Made by the page that shows it, so that a board nobody
 * opened a ticket of doesn't put its thousands in order at each event.
 */
export const createOpenRows = () =>
  createMemo(() => {
    const s = scene()
    return ordered(
      shown().filter((t) => isShown(t, 'open', s) || s.waits.has(t.id)),
      'needs',
      s,
    )
  })

/** What every row shares: a new object only when one of these changes (then every row is computed again). */
export const rowBase = createRoot(() =>
  createMemo(() => {
    const s = board()
    return {
      agents: new Map(agents().map((a) => [a.id, a])),
      projects: new Map(projects().map((p) => [p.id, p])),
      columns: new Map(s.columns.map((c) => [c.id, c.label])),
      stages: s.stages,
      priorities: s.priorities,
      oneProject: scope() !== null,
    }
  }),
)

const lookups = createRoot(() =>
  createMemo(() => {
    const m = meta()
    const rows = all()
    return {
      keys: new Map(rows.map((r) => [r.id, r.key])),
      // Only on a whole board: a part of it would count short.
      subs: complete() ? subtaskStats(rows, m?.done ?? '', m?.canceled ?? null) : null,
    }
  }),
)

const NONE: ReadonlySet<string> = new Set()

export const rowContext = (chosen: ReadonlySet<string> = NONE): RowContext => ({
  ...rowBase(),
  ...lookups(),
  match: matchContext(),
  asks: asksOf(),
  others: others(),
  sending: sending(),
  selected: opened(),
  chosen,
})

export const names: Names = {
  person: signed,
  project: (id) => projectOf(id)?.name ?? 'a project that is gone',
  release: (id) => releases().find((r) => r.id === id)?.name ?? 'a release that is gone',
}

export const personOf = (id: string): { name: string; hue: Hue } => {
  if (id === 'user') return { name: 'You', hue: 'none' }
  const agent = agents().find((a) => a.id === id)
  return { name: agent?.name ?? id, hue: faceHue(agent?.name ?? id, agent?.color) }
}

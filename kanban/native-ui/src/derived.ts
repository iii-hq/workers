/**
 * What several screens work out of the state, once for all of them: the
 * tickets that pass the filters, the stage of each column, what waits and
 * since when, and what a row looks up.
 */

import { createMemo, createRoot } from '@iii-dev/native-ui'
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
  nameOf,
  projectOf,
  projects,
  releases,
  scope,
} from './state'
import { asks, byTicket, sending, waitsOf } from './waiting'

/** The tickets each column shows: every one, or the ones that pass the filters. */
export const passing = createRoot(() =>
  createMemo(() => {
    const f = filters()
    const on = filtering()
    const ctx = matchContext()
    return new Map(lanes().map((l) => [l.id, on ? l.rows.filter((row) => matches(row, f, ctx)) : l.rows]))
  }),
)

const all = createRoot(() => createMemo(() => allRows(lanes())))

export const asksOf = createRoot(() => createMemo(() => byTicket(asks())))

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

export const scene = createRoot(() => createMemo((): Scene => ({ ...board(), waits: waitsOf(all(), asksOf()) })))

const shown = createRoot(() => createMemo(() => [...passing().values()].flat()))
/** Every ticket that passes the filters, in the board's order. */
export const shownRows = (): readonly Summary[] => shown()

/** What waits for the person, the newest question first. */
export const forYou = createRoot(() =>
  createMemo(() => {
    const { waits } = scene()
    return shown()
      .filter((t) => waits.has(t.id))
      .sort((a, b) => (waits.get(b.id) ?? 0) - (waits.get(a.id) ?? 0))
  }),
)

/** What is open, in the order of what needs the person: what the arrows of a ticket go through. */
export const openRows = createRoot(() =>
  createMemo(() => {
    const s = scene()
    return ordered(
      shown().filter((t) => isShown(t, 'open', s) || s.waits.has(t.id)),
      'needs',
      s,
    )
  }),
)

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
  sending: sending(),
  selected: opened(),
  chosen,
})

export const names: Names = {
  person: nameOf,
  project: (id) => projectOf(id)?.name ?? 'a project that is gone',
  release: (id) => releases().find((r) => r.id === id)?.name ?? 'a release that is gone',
}

export const personOf = (id: string) => {
  const agent = agents().find((a) => a.id === id)
  return { name: agent?.name ?? id, hue: faceHue(agent?.name ?? id, agent?.color) }
}

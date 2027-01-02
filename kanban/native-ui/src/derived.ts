/**
 * What several screens work out of the state, once for all of them: the
 * tickets that pass the filters, the stage of each column, what waits and
 * since when, and what a row looks up.
 */

import { createMemo, createRoot, type Hue } from '@iii-dev/native-ui'
import type { Summary } from './api'
import { allRows, subtaskStats } from './board'
import { opened } from './choices'
import { matcher } from './filters'
import { faceHue, isShown, type Names, ordered, type Scene } from './look'
import type { Need } from './overview'
import { every, known, overview, when } from './pulse'
import type { RowContext } from './rows'
import { type Stage, stagesOf } from './stages'
import {
  agents,
  complete,
  filtering,
  filters,
  lanes,
  matchContext,
  meta,
  milestoneOf,
  milestones,
  projectOf,
  projects,
  releases,
  scope,
  signed,
} from './state'
import { asks, byTicket, forOthers, sending, waitsOf } from './waiting'

/** The tickets of a column that pass the filters, worked out again only for a column that changed: null while there are none. */
const judge = createRoot(() =>
  createMemo(() => {
    if (!filtering()) return null
    const f = filters()
    // The clock and this app's own writes only matter to a filter on when a ticket moved.
    const passes = matcher(f, f.updated === 'any' ? { lastVisit: null, now: 0 } : matchContext())
    const seen = new WeakMap<readonly Summary[], Summary[]>()
    return (rows: Summary[]) => {
      let kept = seen.get(rows)
      if (!kept) {
        kept = rows.filter(passes)
        seen.set(rows, kept)
      }
      return kept
    }
  }),
)

/** The tickets each column shows: every one, or the ones that pass the filters. */
export const passing = createRoot(() =>
  createMemo(() => {
    const passes = judge()
    return new Map(lanes().map((l) => [l.id, passes ? passes(l.rows) : l.rows]))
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

/** What the worker says of the tickets on screen. */
const told = createRoot(() =>
  createMemo(() => {
    const o = overview()
    return {
      needs: new Map(o?.for_you.map((n) => [n.ticket.id, n])),
      work: new Map(o?.working.map((w) => [w.ticket.id, w])),
    }
  }),
)

/** Whether a thing that waited when the worker looked still does: the card is newer than what it said. */
const still = (need: Need, t: Pick<Summary, 'met'> & { assignee?: string | null }, stage: Stage | undefined) =>
  need.kind === 'ready'
    ? stage === 'review' && t.met.total > 0 && t.met.met === t.met.total
    : need.kind === 'yours' && t.assignee === 'user' && (stage === 'todo' || stage === 'doing')

/** What waits besides a question: a ticket to look at, and the person's own that are due. */
const needs = createRoot(() =>
  createMemo((): ReadonlyMap<string, Need> => {
    const said = told().needs
    if (!said.size) return said
    const { stages } = board()
    const out = new Map<string, Need>()
    for (const t of all()) {
      const need = said.get(t.id)
      if (need && still(need, t, stages.get(t.status))) out.set(t.id, need)
    }
    return out
  }),
)

/** What a page of its own says of its ticket, by its project's answer: whatever project the root shows, if there is one. */
export const toldOf = (t: Pick<Summary, 'id' | 'project_id' | 'status' | 'met'>) => {
  const o = known(t.project_id ?? every())
  const need = o?.for_you.find((n) => n.ticket.id === t.id && n.kind === 'ready')
  return {
    ready: !!need && still(need, t, board().stages.get(t.status)),
    work: o?.working.find((w) => w.ticket.id === t.id),
  }
}

/** Every thing done means is met, and the person hasn't said so yet. */
export const isReady = (id: string): boolean => needs().get(id)?.kind === 'ready'
/** What the worker says waits on a ticket. */
export const needOf = (id: string) => told().needs.get(id)
/** Who is at work on a ticket, and at what. */
export const workOf = (id: string) => told().work.get(id)

/** The same map until something starts or stops to wait. */
const waiting = createRoot(() =>
  createMemo(
    () => {
      const asked = waitsOf(all(), asksOf(), others())
      for (const [id, need] of needs()) if (!asked.has(id)) asked.set(id, need.at)
      return asked
    },
    new Map(),
    { equals: sameWaits },
  ),
)

/** The same set until somebody starts or stops to work. */
const busy = createRoot(() =>
  createMemo((): ReadonlySet<string> => new Set(told().work.keys()), new Set(), {
    equals: (a, b) => a.size === b.size && [...a].every((id) => b.has(id)),
  }),
)

export const scene = createRoot(() => createMemo((): Scene => ({ ...board(), waits: waiting(), busy: busy() })))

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
export const createOpenRows = (wanted: () => boolean) =>
  createMemo(() => {
    if (!wanted()) return []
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
      milestones: new Map(milestones().map((m) => [m.id, m])),
      today: when().today,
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
  needs: needs(),
  work: told().work,
  sending: sending(),
  selected: opened(),
  chosen,
})

/** The board says what there is: until it is read, nobody knows that one is gone. */
const gone = (what: string) => (meta() ? `a ${what} that is gone` : `a ${what}`)

export const names: Names = {
  person: signed,
  project: (id) => projectOf(id)?.name ?? gone('project'),
  release: (id) => releases().find((r) => r.id === id)?.name ?? gone('release'),
  milestone: (id) => milestoneOf(id)?.name ?? gone('milestone'),
}

export const personOf = (id: string): { name: string; hue: Hue } => {
  if (id === 'user') return { name: 'You', hue: 'none' }
  const agent = agents().find((a) => a.id === id)
  return { name: agent?.name ?? id, hue: faceHue(agent?.name ?? id, agent?.color) }
}

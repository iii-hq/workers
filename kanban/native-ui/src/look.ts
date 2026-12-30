/**
 * The list's way of looking at the board: which tickets, in what order, the
 * sentence that says so, and the marks over its columns. Pure: no `iii`.
 */

import type { Block, Hue, SentencePart } from '@iii-dev/native-ui'
import type { Column, Summary } from './api'
import { movedAt } from './board'
import type { Filters } from './filters'
import { milestonesOf } from './filters'
import { cut, HUES, hueOf, last, listed, priorityLabel, whole } from './format'
import { isOpen, type Stage } from './stages'

export type Order = 'needs' | 'milestone' | 'moved' | 'priority' | 'newest'

/** `show`: `open`, `all`, `waits` (for the person) or `column:<id>`. */
export interface Look {
  show: string
  by: Order
}

export const DEFAULT_LOOK: Look = { show: 'open', by: 'needs' }

export const ORDERS: { id: Order; label: string }[] = [
  { id: 'needs', label: 'what needs me' },
  { id: 'milestone', label: 'milestone' },
  { id: 'moved', label: 'what moved last' },
  { id: 'priority', label: 'priority' },
  { id: 'newest', label: 'the newest' },
]

export const inColumn = (id: string) => `column:${id}`

export function coerceLook(value: unknown): Look {
  const v = (value && typeof value === 'object' ? value : {}) as Partial<Record<keyof Look, unknown>>
  return {
    show: typeof v.show === 'string' && /^(open|all|waits|column:.+)$/.test(v.show) ? v.show : DEFAULT_LOOK.show,
    by: ORDERS.find((o) => o.id === v.by)?.id ?? DEFAULT_LOOK.by,
  }
}

/** What the list needs to know of the board. */
export interface Scene {
  columns: readonly Column[]
  stages: ReadonlyMap<string, Stage>
  priorities: readonly string[]
  /** Ticket id → when what waits there was asked (epoch ms; 0 = nobody knows); absent = nothing waits. */
  waits: ReadonlyMap<string, number>
  /** The tickets an agent is at work on now. */
  busy: ReadonlySet<string>
}

/** What a milestone is called, where it stands in its project. */
export interface Place {
  id: string
  n: number
  name: string
}

/** What the list shows; a column that is gone (the board's columns changed) shows what is open. */
export const showOf = (look: Look, columns: readonly Column[]) =>
  look.show.startsWith('column:') && !columns.some((c) => inColumn(c.id) === look.show) ? 'open' : look.show

export function isShown(t: Summary, show: string, scene: Scene): boolean {
  if (show === 'all') return true
  if (show === 'waits') return scene.waits.has(t.id)
  if (show === 'open') return isOpen(scene.stages.get(t.status))
  return show === inColumn(t.status)
}

/** What is nearest to done comes first: what is in review, then what is worked on, then what is to do. */
const STAGE_ORDER: Stage[] = ['review', 'doing', 'todo', 'done', 'canceled']

/** Column id → its place in the order of what needs the person; a backlog comes after what is to do next. */
export function columnOrder(scene: Pick<Scene, 'columns' | 'stages'>): Map<string, number> {
  const place = (c: Column, i: number) => {
    const stage = STAGE_ORDER.indexOf(scene.stages.get(c.id) ?? 'doing')
    return stage * 100 + (STAGE_ORDER[stage] === 'todo' ? scene.columns.length - i : i)
  }
  const sorted = scene.columns.map((c, i) => ({ id: c.id, at: place(c, i) })).sort((a, b) => a.at - b.at)
  return new Map(sorted.map((c, i) => [c.id, i]))
}

/** `rows` with the smallest number first, equal ones as they were. Each is worked out once: a board has thousands. */
function byNumber(rows: readonly Summary[], of: (t: Summary) => number): Summary[] {
  return rows
    .map((t) => ({ t, n: of(t) }))
    .sort((a, b) => a.n - b.n)
    .map((x) => x.t)
}

/** The same where the numbers are few: no sort at all. */
function byPlace(rows: readonly Summary[], of: (t: Summary) => number): Summary[] {
  const places: Summary[][] = []
  for (const t of rows) {
    const at = of(t)
    places[at] ??= []
    places[at].push(t)
  }
  // A place nobody is in is a hole: flat() steps over it.
  return places.flat()
}

/**
 * `rows` (in the board's order) in the order asked for. By milestone, they are in the order of what needs the person:
 * `byMilestone` puts each under its own.
 */
export function ordered(rows: readonly Summary[], by: Order, scene: Scene): Summary[] {
  if (by === 'moved') return byNumber(rows, (t) => -(movedAt(t) || 0))
  if (by === 'newest') return byNumber(rows, (t) => -(Date.parse(t.created_at) || 0))
  const place = columnOrder(scene)
  const columns = place.size + 1
  const at = (t: Summary) => place.get(t.status) ?? place.size
  if (by === 'priority') {
    const most = scene.priorities.length
    const rank = new Map(scene.priorities.map((p, i) => [p, most - 1 - i]))
    return byPlace(rows, (t) => (rank.get(t.priority) ?? most) * columns + at(t))
  }
  const { waits, busy } = scene
  const calm = byPlace(
    waits.size ? rows.filter((t) => !waits.has(t.id)) : rows,
    busy.size ? (t) => (busy.has(t.id) ? 0 : columns) + at(t) : at,
  )
  if (!waits.size) return calm
  return [
    ...byNumber(
      rows.filter((t) => waits.has(t.id)),
      (t) => -(waits.get(t.id) ?? 0),
    ),
    ...calm,
  ]
}

export interface Section {
  id: string
  title: string
  waits: boolean
  rows: Summary[]
}

/** A section per milestone, in their order, then what is in none: a ticket of several stands under the first of them. */
export function byMilestone(rows: readonly Summary[], places: readonly Place[]): Section[] {
  const out = new Map<string, Section>()
  for (const m of [...places, { id: '', name: 'No milestone' }])
    out.set(m.id, { id: m.id, title: m.name, waits: false, rows: [] })
  const order = places.map((m) => m.id)
  for (const t of rows) {
    const first = order.find((id) => t.milestone_ids.includes(id))
    out.get(first ?? '')?.rows.push(t)
  }
  return [...out.values()].filter((s) => s.rows.length)
}

/** What waits for the person, then a section per column, of rows already in the order of what needs them. */
export function sectionsOf(rows: readonly Summary[], scene: Scene): Section[] {
  const out: Section[] = []
  for (const t of rows) {
    const waits = scene.waits.has(t.id)
    const busy = scene.busy.has(t.id)
    const id = waits ? 'waits' : busy ? 'busy' : inColumn(t.status)
    if (last(out)?.id !== id) {
      const label = scene.columns.find((c) => c.id === t.status)?.label ?? t.status
      out.push({ id, title: waits ? 'Waits for you' : busy ? 'An agent is on it' : label, waits, rows: [] })
    }
    last(out)?.rows.push(t)
  }
  return out
}

// ── The sentence ────────────────────────────────────────────────────────────

export interface Names {
  /** `owner`: whose agent it is, on a team's board. */
  person(id: string, owner?: string | null): string
  project(id: string): string
  release(id: string): string
  milestone(id: string): string
}

/** What a filter's words hold at most, so that one long name can't fill the sentence. */
const MOST = 40
export const some = (words: string[], none: string) =>
  words.length > 2
    ? `${cut(words[0], MOST)} and ${words.length - 1} more`
    : listed(words.map((w) => cut(w || none, MOST)))

export function showWords(show: string, columns: readonly Column[]): string {
  if (show === 'all') return 'every ticket'
  if (show === 'waits') return 'what waits for me'
  const column = columns.find((c) => inColumn(c.id) === show)
  return column ? `tickets in ${cut(column.label, MOST)}` : 'open tickets'
}

export const whoWords = (f: Filters, names: Names) =>
  f.assignees.length
    ? some(
        f.assignees.map((id) => (id === 'user' ? 'me' : id ? names.person(id) : 'nobody yet')),
        '',
      )
    : 'anyone'

export const milestoneWords = (f: Filters, names: Names) =>
  f.milestones.length
    ? some(
        f.milestones.map((id) => (id ? names.milestone(id) : 'no milestone')),
        '',
      )
    : 'any milestone'

/** The filters that have no slot of their own in the sentence, in words: `labelled api`, `in release Phase 2`. */
export function otherWords(f: Filters, names: Names): { id: string; before: string; text: string }[] {
  const out: { id: string; before: string; text: string }[] = []
  if (f.priorities.length)
    out.push({ id: 'priorities', before: 'with priority', text: some(f.priorities.map(priorityLabel), '') })
  if (f.labels.length)
    out.push({
      id: 'labels',
      before: f.labels.length > 1 && f.labelMode === 'any' ? 'labelled any of' : 'labelled',
      text: some(f.labels, ''),
    })
  if (f.releases.length) {
    const none = f.releases.length === 1 && !f.releases[0]
    out.push({
      id: 'releases',
      before: none ? 'in' : 'in release',
      text: none
        ? 'no release'
        : some(
            f.releases.map((id) => (id ? names.release(id) : 'none')),
            '',
          ),
    })
  }
  if (f.updated !== 'any')
    out.push({
      id: 'updated',
      before: 'that moved',
      text: {
        visit: 'since my last visit',
        today: 'in the last 24 hours',
        week: 'in the last 7 days',
        older: 'over 7 days ago',
      }[f.updated],
    })
  if (f.q.trim()) out.push({ id: 'q', before: 'saying', text: `“${cut(f.q.trim(), MOST)}”` })
  return out
}

const projectWords = (f: Filters, names: Names) => {
  if (!f.projects.length) return 'of every project'
  if (f.projects.length === 1 && !f.projects[0]) return 'of no project'
  return `of ${some(
    f.projects.map((id) => (id ? names.project(id) : 'no project')),
    '',
  )}`
}

/**
 * `Show open tickets of Webhooks v2, with anyone, by what needs me.` Each slot
 * opens its own choice. `short` leaves out what a phone's header already says.
 */
export function sentenceOf(
  look: Look,
  f: Filters,
  columns: readonly Column[],
  names: Names,
  short: boolean,
  /** The project on screen has milestones: which of them is a slot too. */
  placed = false,
): SentencePart[] {
  const show = showWords(showOf(look, columns), columns)
  const slot = (id: string, text: string, label: string): SentencePart => ({
    id,
    // Whole on its line, unless it would leave the line half empty.
    text: text.length < 24 ? whole(text) : text,
    label,
  })
  const parts: SentencePart[] = short
    ? [slot('show', show.charAt(0).toUpperCase() + show.slice(1), 'Which tickets')]
    : ['Show', slot('show', show, 'Which tickets'), projectWords(f, names)]
  if (placed || f.milestones.length) parts.push(', in', slot('milestone', milestoneWords(f, names), 'Which milestone'))
  parts.push(', with', slot('who', whoWords(f, names), 'Whose'))
  for (const other of otherWords(f, names)) parts.push(`, ${other.before}`, slot(other.id, other.text, 'Filters'))
  parts.push(', by', slot('by', ORDERS.find((o) => o.id === look.by)?.label ?? '', 'In what order'), '.')
  return parts
}

// ── The marks over the columns ──────────────────────────────────────────────

/** A part of a mark: how many, what a touch asks for. */
export interface Part {
  id: string
  label: string
  value: number
  hue: string
  tone: string
  /** How the tickets of a column are drawn everywhere (`Meter.states`). */
  state?: Block['state']
}

/** A Meter holds 16. */
const MOST_PARTS = 14

const STAGE_TONE: Record<Stage, string> = {
  review: 'secondary',
  doing: 'accent',
  todo: 'faint',
  done: 'muted',
  canceled: 'dim',
}

/** What waits, then each column that has something: the ones the list can show. `hue`, the project's own. */
export function nowParts(rows: readonly Summary[], show: string, scene: Scene, hue: Hue): Part[] {
  const every = show === 'all'
  const counts = new Map<string, number>()
  let waiting = 0
  for (const t of rows) {
    if (scene.waits.has(t.id)) waiting += 1
    counts.set(t.status, (counts.get(t.status) ?? 0) + 1)
  }
  const place = columnOrder(scene)
  const columns = scene.columns
    .filter((c) => (counts.get(c.id) ?? 0) > 0 && (every || isOpen(scene.stages.get(c.id)) || show === inColumn(c.id)))
    .sort((a, b) => (place.get(a.id) ?? 0) - (place.get(b.id) ?? 0))
    .map((c): Part => {
      const stage = scene.stages.get(c.id) ?? 'doing'
      const own = hue !== 'none' && (stage === 'doing' || stage === 'review')
      // The backlog is behind what is to do next.
      const behind =
        stage === 'todo' &&
        scene.columns.some((x, i) => i > scene.columns.indexOf(c) && scene.stages.get(x.id) === 'todo')
      return {
        id: inColumn(c.id),
        label: c.label,
        value: counts.get(c.id) ?? 0,
        hue: own ? hue : 'none',
        tone: own ? 'default' : behind ? 'dim' : STAGE_TONE[stage],
        ...(own && { state: stage }),
      }
    })
  const waits: Part = { id: 'waits', label: 'Waits for you', value: waiting, hue: 'amber', tone: 'attention' }
  return [...(waiting ? [waits] : []), ...columns].slice(0, MOST_PARTS)
}

/** Amber waits for the person and green is in time: nobody's face is in one of them. */
const FACES: Hue[] = HUES.filter((h) => h !== 'amber' && h !== 'green')

/** The colour of an agent, on their face and on the marks: their own, or one picked from the name. */
export function faceHue(name: string, color: string | null | undefined): Hue {
  const own = hueOf(color)
  if (!name || FACES.includes(own)) return own
  let sum = 0
  for (let i = 0; i < name.length; i++) sum += name.charCodeAt(i)
  return FACES[sum % FACES.length]
}

export function whoParts(rows: readonly Summary[], person: (id: string) => { name: string; hue: Hue }): Part[] {
  const counts = new Map<string, number>()
  for (const t of rows) counts.set(t.assignee ?? '', (counts.get(t.assignee ?? '') ?? 0) + 1)
  return [...counts]
    .sort(([a, n], [b, m]) => Number(!a) - Number(!b) || m - n || (a < b ? -1 : 1))
    .slice(0, MOST_PARTS)
    .map(([id, value]) => {
      if (!id) return { id, label: 'Nobody yet', value, hue: 'none', tone: 'dim' }
      if (id === 'user') return { id, label: 'You', value, hue: 'none', tone: 'accent' }
      const { name, hue } = person(id)
      return { id, label: name, value, hue, tone: 'default' }
    })
}

/** How the tickets divide between the milestones, each in the project's colour, and the ones in none. */
export function milestoneParts(rows: readonly Summary[], places: readonly Place[], hue: Hue): Part[] {
  const counts = new Map<string, number>()
  for (const t of rows) for (const id of milestonesOf(t)) counts.set(id, (counts.get(id) ?? 0) + 1)
  const parts = places.map(
    ({ id, name }): Part => ({
      id,
      label: name,
      value: counts.get(id) ?? 0,
      hue,
      tone: hue === 'none' ? 'secondary' : 'default',
    }),
  )
  const none: Part = { id: '', label: 'No milestone', value: counts.get('') ?? 0, hue: 'none', tone: 'dim' }
  return [...parts.filter((p) => p.value).slice(0, MOST_PARTS), ...(none.value ? [none] : [])]
}

const WEEK = 7 * 24 * 60 * 60 * 1000

/** What moved in the last seven days, and what didn't. */
export function movedParts(rows: readonly Summary[], now: number): Part[] {
  const week = rows.filter((t) => movedAt(t) >= now - WEEK).length
  const part = (id: string, label: string, value: number, tone: string): Part => ({
    id,
    label,
    value,
    hue: 'none',
    tone,
  })
  return [
    part('week', 'In the last 7 days', week, 'secondary'),
    part('older', 'Before that', rows.length - week, 'dim'),
  ].filter((p) => p.value > 0)
}

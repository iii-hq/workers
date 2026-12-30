/**
 * The geometry behind the Resources, History and Policies drawings: plain
 * numbers in, plain numbers out, so the drawings stay thin and the placement
 * can be tested without a browser.
 */

import type { ActivitySummary, HistoryEntry } from './types'
import { didNotWord, stateWord, toneOf, type Tone } from './model'

const clamp = (n: number, lo = 0, hi = 1) => Math.min(hi, Math.max(lo, n))

// --- arc gauges -----------------------------------------------------------------

/** A gauge is open at the bottom: it sweeps this many degrees, from the lower left to the lower right. */
export const SWEEP = 240
const FIRST = -SWEEP / 2

/** A point on a circle; 0 degrees is the top, angles grow clockwise. */
export function polar(cx: number, cy: number, r: number, deg: number): { x: number; y: number } {
  const rad = ((deg - 90) * Math.PI) / 180
  return { x: round(cx + r * Math.cos(rad)), y: round(cy + r * Math.sin(rad)) }
}

const round = (n: number) => Math.round(n * 100) / 100

/** The angle where a fraction of the full arc ends. */
export function angleOf(fraction: number): number {
  return FIRST + SWEEP * clamp(fraction)
}

/** An SVG arc path between two angles (empty when they are the same). */
export function arcPath(cx: number, cy: number, r: number, from: number, to: number): string {
  if (to - from < 0.01) return ''
  const a = polar(cx, cy, r, from)
  const b = polar(cx, cy, r, to)
  return `M${a.x},${a.y} A${r},${r} 0 ${to - from > 180 ? 1 : 0} 1 ${b.x},${b.y}`
}

/** The arc of a gauge that is `fraction` full. */
export function gaugePath(cx: number, cy: number, r: number, fraction: number): string {
  return arcPath(cx, cy, r, FIRST, angleOf(fraction))
}

/** The whole track behind it. */
export function trackPath(cx: number, cy: number, r: number): string {
  return arcPath(cx, cy, r, FIRST, FIRST + SWEEP)
}

/** A short tick across the arc at a fraction (the limit mark). */
export function tickLine(cx: number, cy: number, r: number, fraction: number, half = 4): { x1: number; y1: number; x2: number; y2: number } {
  const deg = angleOf(fraction)
  const a = polar(cx, cy, r - half, deg)
  const b = polar(cx, cy, r + half, deg)
  return { x1: a.x, y1: a.y, x2: b.x, y2: b.y }
}

export type Fill = 'ok' | 'warn' | 'alert'

/** Where the arc turns from calm to careful to over: a reading of the same figures, not a setting. */
export function fillOf(fraction: number): Fill {
  return fraction >= 1 ? 'alert' : fraction >= 0.8 ? 'warn' : 'ok'
}

// --- treemap --------------------------------------------------------------------

export interface Rect {
  x: number
  y: number
  w: number
  h: number
}

export interface Cell {
  key: string
  value: number
}

/** Cells never shrink below this share of the whole, so a small owner stays something you can open. */
const MIN_SHARE = 0.04

/** Squarified layout: the cells fill `rect`, each with an area in proportion to its value. */
export function squarify(cells: Cell[], rect: Rect): { key: string; rect: Rect }[] {
  if (cells.length === 0 || rect.w <= 0 || rect.h <= 0) return []
  const raw = cells.map((c) => Math.max(0, c.value))
  const total = raw.reduce((a, b) => a + b, 0)
  const floor = (total > 0 ? total : cells.length) * MIN_SHARE
  const values = raw.map((v) => (total > 0 ? Math.max(v, floor) : 1))
  const sum = values.reduce((a, b) => a + b, 0)
  const order = cells.map((c, i) => ({ key: c.key, area: (values[i] / sum) * rect.w * rect.h })).sort((a, b) => b.area - a.area)
  const out: { key: string; rect: Rect }[] = []
  let free = { ...rect }
  let row: typeof order = []
  const worst = (r: typeof order, side: number) => {
    const s = r.reduce((a, c) => a + c.area, 0)
    const max = Math.max(...r.map((c) => c.area))
    const min = Math.min(...r.map((c) => c.area))
    return Math.max((side * side * max) / (s * s), (s * s) / (side * side * min))
  }
  const place = (r: typeof order) => {
    const s = r.reduce((a, c) => a + c.area, 0)
    const horizontal = free.w >= free.h
    // A row lies along the shorter side.
    const thick = s / (horizontal ? free.h : free.w)
    let offset = 0
    for (const c of r) {
      const length = c.area / thick
      out.push({ key: c.key, rect: horizontal ? { x: free.x, y: free.y + offset, w: thick, h: length } : { x: free.x + offset, y: free.y, w: length, h: thick } })
      offset += length
    }
    free = horizontal ? { x: free.x + thick, y: free.y, w: free.w - thick, h: free.h } : { x: free.x, y: free.y + thick, w: free.w, h: free.h - thick }
  }
  for (const cell of order) {
    const side = Math.min(free.w, free.h)
    if (row.length === 0 || worst([...row, cell], side) <= worst(row, side)) row.push(cell)
    else {
      place(row)
      row = [cell]
    }
  }
  if (row.length > 0) place(row)
  return out
}

export interface TreeInput {
  key: string
  value: number
  children: Cell[]
}

export interface TreeCell {
  key: string
  rect: Rect
  children: { key: string; rect: Rect }[]
}

/** The strip for a project's name, in the same units as the layout (the drawing is 100 wide and 50 tall). */
export const TREE_HEADER = 7
export const TREE_W = 100
export const TREE_H = 50

/** Machine → project → activity, in a 100 × 50 space the drawing stretches over its box. */
export function nestedTreemap(projects: TreeInput[]): TreeCell[] {
  return squarify(
    projects.map((p) => ({ key: p.key, value: p.value })),
    { x: 0, y: 0, w: TREE_W, h: TREE_H },
  ).map(({ key, rect }) => {
    const owner = projects.find((p) => p.key === key)
    const inner: Rect = { x: rect.x, y: rect.y + TREE_HEADER, w: rect.w, h: Math.max(0, rect.h - TREE_HEADER) }
    return { key, rect, children: squarify(owner?.children ?? [], inner) }
  })
}

// --- ports ----------------------------------------------------------------------

export interface PortNode {
  port: number
  owner: string | null
}

/** Owners in the order they first appear, each with the ports it holds; ports nobody owns come last. */
export function portGroups(ports: PortNode[]): { owner: string | null; ports: number[] }[] {
  const groups = new Map<string | null, number[]>()
  for (const p of ports) groups.set(p.owner, [...(groups.get(p.owner) ?? []), p.port])
  const owned = [...groups.entries()].filter(([o]) => o !== null)
  const free = groups.has(null) ? [[null, groups.get(null) as number[]] as const] : []
  return [...owned, ...free].map(([owner, list]) => ({ owner, ports: [...new Set(list)].sort((a, b) => a - b) }))
}

// --- timeline -------------------------------------------------------------------

export interface TimelineCommand {
  id: string
  at: number
  action: string
  /** local | agent | cloud | channel */
  origin: string
  /** The channel it came from, when it did. */
  channel?: string | null
  /** Who answered there. */
  person?: string | null
  status: string
  activity_id: string | null
  project_id: string | null
  /** What it says, when its action alone doesn't: "Disconnected Telegram", and what went with it. */
  word?: string
  detail?: string | null
  /** What the command did, from the preview it confirmed. */
  counts: { stopped: number; kept: number; skipped: number } | null
}

export type LaneBy = 'project' | 'agent'

export interface Bar {
  id: string
  activity_id: string
  name: string
  tone: Tone
  from: number
  to: number
  /** Still going: the bar reaches "now". */
  live: boolean
  state: string
}

export type MarkerShape = 'diamond' | 'round'
export type MarkerTone = 'fail' | 'wait' | 'warn' | 'ink'

export interface Marker {
  id: string
  at: number
  shape: MarkerShape
  tone: MarkerTone
  /** In words, never the internal type. */
  word: string
  activity_id: string | null
  /** Until when it held: the end of the history when it still does. */
  until?: number
  /** A fix sent with no approval. */
  sent?: boolean
  /** For a command: who asked. */
  origin?: string
  command?: TimelineCommand
}

export interface Row {
  bars: Bar[]
  markers: Marker[]
}

export interface Lane {
  key: string
  label: string
  count: number
  rows: Row[]
}

export interface Timeline {
  from: number
  to: number
  lanes: Lane[]
}

/** What an event on the machine is called, in words. */
export function eventWord(e: Pick<HistoryEntry, 'type' | 'from' | 'to' | 'detail'>): string {
  switch (e.type) {
    case 'state':
      return `${stateWord(e.from ?? 'unknown')} → ${stateWord(e.to ?? 'unknown')}`
    case 'command':
      return `Command: ${e.to ?? 'run'}`
    case 'health':
      if (e.detail?.startsWith('did_not_')) {
        const word = didNotWord(e.detail.slice('did_not_'.length))
        return e.from === 'degraded' ? `${word}: over` : word
      }
      return e.to === 'degraded' ? 'Stopped answering' : e.from === 'degraded' ? 'Answers again' : 'Health changed'
    case 'file_changed_by_the_fix':
      return 'Changed a file without asking'
    case 'sent_by_the_fix':
      return 'Sent the fix without asking'
    case 'kept':
      return 'Kept running'
    case 'relation_added':
      return 'Joined to another activity'
    case 'relation_removed':
      return 'Left another activity'
    case 'created':
      return 'Appeared'
    case 'attention':
      return 'Asked you'
    default:
      return e.type.replace(/_/g, ' ').replace(/^./, (c) => c.toUpperCase())
  }
}

/** A history entry as a marker on the timeline, or nothing when it is only a change of state. */
export function markerOf(e: HistoryEntry): Marker | null {
  const base = { id: `h${e.seq}`, at: e.at ?? 0, activity_id: e.activity_id, word: eventWord(e) }
  if (e.at == null) return null
  if (e.type === 'state') {
    if (e.to === 'failed' || e.to === 'crashed') return { ...base, shape: 'diamond', tone: 'fail' }
    if (e.to === 'orphaned' || e.to === 'lost') return { ...base, shape: 'diamond', tone: 'warn', word: 'Found with no owner' }
    if (e.to === 'awaiting_approval' || e.to === 'waiting') return { ...base, shape: 'diamond', tone: 'wait', word: 'Asked you' }
    return null
  }
  // The end of a period is where its line ends (`buildTimeline`).
  if (e.type === 'health') return e.to === 'degraded' && e.from !== 'degraded' ? { ...base, shape: 'diamond', tone: 'warn' } : null
  if (e.type === 'sent_by_the_fix') return { ...base, shape: 'round', tone: 'ink', sent: true }
  if (e.type === 'attention') return { ...base, shape: 'diamond', tone: 'wait' }
  return null
}

/** The part of the timeline a time falls at, from 0 to 1. */
export function xOf(t: number, from: number, to: number): number {
  return to > from ? clamp((t - from) / (to - from)) : 0
}

/** Greedy packing: each activity takes the first row where it does not overlap another. */
export function packRows<T extends { from: number; to: number }>(items: T[]): T[][] {
  const rows: { end: number; items: T[] }[] = []
  for (const item of [...items].sort((a, b) => a.from - b.from)) {
    const row = rows.find((r) => r.end <= item.from)
    if (row) {
      row.items.push(item)
      row.end = item.to
    } else rows.push({ end: item.to, items: [item] })
  }
  return rows.map((r) => r.items)
}

const WINDOW_MIN_MS = 5 * 60_000
const WINDOW_MAX_MS = 7 * 86_400_000

interface TimelineInput {
  activities: ActivitySummary[]
  history: HistoryEntry[]
  commands: TimelineCommand[]
  now: number
  by: LaneBy
  projectName: (id: string | null) => string
}

/** The bars of one activity: a segment per state it passed through. */
export function barsOf(a: ActivitySummary, states: HistoryEntry[], now: number): Bar[] {
  const start = a.started_at ?? states[0]?.at ?? null
  if (start == null) return []
  const finished = a.finished_at ?? null
  const end = finished ?? now
  const changes = states.filter((e) => e.at != null && e.to).sort((x, y) => (x.at ?? 0) - (y.at ?? 0) || x.seq - y.seq)
  const out: Bar[] = []
  let at = start
  let state = changes[0]?.from ?? changes[0]?.to ?? a.observed_state
  const push = (from: number, to: number, s: string, live: boolean) => {
    if (to <= from && !live) return
    out.push({ id: `${a.id}:${out.length}`, activity_id: a.id, name: a.name, tone: toneOf({ observed_state: s }), from, to: Math.max(to, from), live, state: s })
  }
  for (const change of changes) {
    const when = clamp(change.at as number, start, end)
    push(at, when, state, false)
    at = when
    state = change.to as string
  }
  push(at, end, changes.length > 0 ? state : a.observed_state, finished == null)
  return out.length === 0 ? [{ id: `${a.id}:0`, activity_id: a.id, name: a.name, tone: toneOf(a), from: start, to: end, live: finished == null, state: a.observed_state }] : out
}

/** Lanes of bars and markers over the window the history covers. */
export function buildTimeline({ activities, history, commands, now, by, projectName }: TimelineInput): Timeline {
  const byId = new Map(activities.map((a) => [a.id, a]))
  const laneOf = (a: ActivitySummary | undefined, projectId: string | null): { key: string; label: string } => {
    if (by === 'agent') {
      const root = a ? (byId.get(a.root_id ?? a.id) ?? a) : undefined
      return root ? { key: root.id, label: root.name } : { key: '_machine', label: 'Machine' }
    }
    const id = a?.project_id ?? projectId
    if (id) return { key: id, label: projectName(id) }
    return a && a.kind.startsWith('worker') ? { key: '_infra', label: 'Infrastructure' } : { key: '_machine', label: 'Machine' }
  }
  const states = new Map<string, HistoryEntry[]>()
  for (const e of history) if (e.type === 'state' && e.activity_id) states.set(e.activity_id, [...(states.get(e.activity_id) ?? []), e])
  const times: number[] = []
  for (const e of history) if (e.at != null) times.push(e.at)
  for (const c of commands) times.push(c.at)
  // Only activities the loaded history touches, or that are still running, belong on the timeline.
  const shown = activities.filter((a) => a.finished_at == null || states.has(a.id))
  for (const a of shown) if (a.started_at != null) times.push(a.started_at)
  const from0 = times.length > 0 ? Math.min(...times) : now - WINDOW_MIN_MS
  const from = clamp(from0, now - WINDOW_MAX_MS, now - WINDOW_MIN_MS)
  const bars = new Map<string, { label: string; bars: Bar[] }>()
  for (const a of shown) {
    const lane = laneOf(a, null)
    const entry = bars.get(lane.key) ?? { label: lane.label, bars: [] }
    for (const b of barsOf(a, states.get(a.id) ?? [], now)) if (b.to >= from) entry.bars.push({ ...b, from: Math.max(b.from, from) })
    bars.set(lane.key, entry)
  }
  const markers = new Map<string, Marker[]>()
  const addMarker = (key: string, label: string, m: Marker) => {
    if (m.at < from) return
    markers.set(key, [...(markers.get(key) ?? []), m])
    if (!bars.has(key)) bars.set(key, { label, bars: [] })
  }
  for (const e of history) {
    const m = markerOf(e)
    if (!m) continue
    if (e.type === 'health') {
      // It holds until the entry that ends it, or until now while the activity says so.
      const ends = history.flatMap((x) => (x.type === 'health' && x.from === 'degraded' && x.detail === e.detail && x.activity_id === e.activity_id && x.seq > e.seq && x.at != null ? [x.at] : []))
      const did_not = byId.get(e.activity_id ?? '')?.did_not
      m.until = ends.length ? Math.min(...ends) : did_not && e.detail === `did_not_${did_not.action}` ? now : undefined
    }
    const lane = laneOf(e.activity_id ? byId.get(e.activity_id) : undefined, null)
    addMarker(lane.key, lane.label, m)
  }
  for (const c of commands) {
    const a = c.activity_id ? byId.get(c.activity_id) : undefined
    const lane = laneOf(a, c.project_id)
    addMarker(lane.key, lane.label, { id: `c${c.id}`, at: c.at, shape: 'round', tone: c.status === 'failed' ? 'fail' : 'ink', word: c.word ?? commandWord(c.action), activity_id: c.activity_id, origin: c.origin, command: c })
  }
  const lanes: Lane[] = [...bars.entries()]
    .map(([key, v]) => {
      const rows = packRows(v.bars.map((b) => ({ ...b }))).map<Row>((list) => ({ bars: list, markers: [] }))
      if (rows.length === 0) rows.push({ bars: [], markers: [] })
      const rowOf = (m: Marker) => {
        const mine = rows.findIndex((r) => r.bars.some((b) => b.activity_id === m.activity_id))
        return mine >= 0 ? mine : 0
      }
      for (const m of markers.get(key) ?? []) rows[rowOf(m)].markers.push(m)
      return { key, label: v.label, count: new Set(v.bars.map((b) => b.activity_id)).size, rows }
    })
    .sort((a, b) => laneRank(a.key) - laneRank(b.key) || a.label.localeCompare(b.label))
  return { from, to: now, lanes }
}

const laneRank = (key: string) => (key === '_infra' ? 1 : key === '_machine' ? 2 : 0)

export function commandWord(action: string): string {
  return action ? action.charAt(0).toUpperCase() + action.slice(1).replace(/_/g, ' ') : 'Command'
}

/** `bins` equal slices of the window and how many events fall in each, for the scrubber's density marks. */
export function density(times: number[], from: number, to: number, bins: number): number[] {
  const out = new Array<number>(bins).fill(0)
  for (const t of times) if (t >= from && t <= to) out[Math.min(bins - 1, Math.floor(xOf(t, from, to) * bins))]++
  return out
}

/** Five evenly spaced times for the axis. */
export function ticks(from: number, to: number, n = 5): number[] {
  return Array.from({ length: n }, (_, i) => from + ((to - from) * i) / (n - 1))
}

/** The bars a playhead at `at` crosses. */
export function barsAt(timeline: Timeline, at: number): Bar[] {
  return timeline.lanes.flatMap((l) => l.rows.flatMap((r) => r.bars)).filter((b) => b.from <= at && at <= b.to)
}

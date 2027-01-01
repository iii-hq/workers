/**
 * The board filters (design §8.2, §8.6), the console UI's ui/src/filters.ts
 * without the saved views: the same shape (so a stored value reads the same),
 * the same matching and facet counts. The text filter is a plain substring of
 * the key or the title, never a regex (SDK README › Pitfalls).
 */

import type { Summary } from './api'
import { movedAt } from './board'

export type UpdatedWindow = 'any' | 'visit' | 'today' | 'week' | 'older'

export interface Filters {
  /** Key (`KAN-12`, `12`, `#12`) or title substring. */
  q: string
  labels: string[]
  /** `any`: at least one of `labels`; `all`: every one. */
  labelMode: 'any' | 'all'
  /** Agent profile ids; `''` = unassigned. */
  assignees: string[]
  priorities: string[]
  updated: UpdatedWindow
  /** Project ids; `''` = no project. */
  projects: string[]
  /** Release ids; `''` = no release. */
  releases: string[]
  /** Milestone ids; `''` = in none. */
  milestones: string[]
}

export type FacetKey = 'labels' | 'assignees' | 'priorities' | 'updated' | 'projects' | 'releases' | 'milestones'
type FilterKey = 'q' | FacetKey

/** `lastVisit`: when the board was last seen here; `own`: ticket id → the `updated_at` of this app's last write to it. */
export interface MatchContext {
  lastVisit: string | null
  now: number
  own?: ReadonlyMap<string, string>
}

export const EMPTY_FILTERS: Filters = {
  q: '',
  labels: [],
  labelMode: 'any',
  assignees: [],
  priorities: [],
  updated: 'any',
  projects: [],
  releases: [],
  milestones: [],
}

export const UPDATED_WINDOWS: { id: UpdatedWindow; label: string }[] = [
  { id: 'any', label: 'Any time' },
  { id: 'visit', label: 'Since last visit' },
  { id: 'today', label: '24 hours' },
  { id: 'week', label: '7 days' },
  { id: 'older', label: 'Before that' },
]

const DAY = 24 * 60 * 60 * 1000

/** A stored last visit, or null when it is missing or not a date. */
export function validVisit(raw: unknown): string | null {
  return typeof raw === 'string' && raw && !Number.isNaN(Date.parse(raw)) ? raw : null
}

/** The last visit read last, so that a board of thousands reads it once. */
let visit: { raw: string | null; at: number | null } = { raw: null, at: null }

/** The moment in ms a window turns on, or null when it filters nothing. */
export function updatedSince(window: UpdatedWindow, ctx: MatchContext): number | null {
  switch (window) {
    case 'visit': {
      if (visit.raw !== ctx.lastVisit) {
        const raw = validVisit(ctx.lastVisit)
        visit = { raw: ctx.lastVisit, at: raw ? Date.parse(raw) : null }
      }
      return visit.at
    }
    // Counted back from now, as the week is: the script has no clock of the person's timezone to start a day by.
    case 'today':
      return ctx.now - DAY
    case 'week':
    case 'older':
      return ctx.now - 7 * DAY
    default:
      return null
  }
}

/** The ticket is exactly what this app last wrote; a later edit by someone else is not. */
function isOwnWrite(ticket: Summary, ctx: MatchContext): boolean {
  const wrote = ctx.own?.get(ticket.id)
  return wrote !== undefined && Date.parse(wrote) >= movedAt(ticket)
}

/** Changed by someone else after the last visit (false on a first visit). */
export function isChangedSinceVisit(ticket: Summary, ctx: MatchContext): boolean {
  const since = updatedSince('visit', ctx)
  return since !== null && movedAt(ticket) > since && !isOwnWrite(ticket, ctx)
}

function updatedAfter(ticket: Summary, window: UpdatedWindow, since: number, ctx: MatchContext): boolean {
  const at = movedAt(ticket)
  if (window === 'older') return !(at >= since)
  return window === 'visit' ? at > since && !isOwnWrite(ticket, ctx) : at >= since
}

const PLAIN = /^[\x20-\x7e]*$/

/** Lower case without accents: "acentuacao" finds "acentuação". */
export function fold(text: string): string {
  return (PLAIN.test(text) ? text : text.normalize('NFD').replace(/\p{M}/gu, '')).toLowerCase()
}

/** What a search looks through, worked out once per version of a ticket: each letter typed asks every one of them. */
const sought = new WeakMap<Summary, { key: string; title: string }>()
export function soughtIn(ticket: Summary): { key: string; title: string } {
  let its = sought.get(ticket)
  if (!its) {
    its = { key: ticket.key.toLowerCase(), title: fold(ticket.title) }
    sought.set(ticket, its)
  }
  return its
}

const DIGITS = /^\d+$/

/** The query folded once for the board and every facet count: a pasted page of text took 99 ms in one step. */
let lastQuery = { raw: '', folded: '' }
function foldedQuery(raw: string): string {
  if (lastQuery.raw !== raw) lastQuery = { raw, folded: fold(raw.trim()) }
  return lastQuery.folded
}

/** Whether a ticket has the words, or a number that begins like them; null while nothing is looked for. */
function finder(raw: string): ((t: Summary) => boolean) | null {
  const q = foldedQuery(raw)
  if (!q) return null
  const digits = q.startsWith('#') ? q.slice(1) : q
  const byNumber = DIGITS.test(digits)
  return (t) => {
    const { key, title } = soughtIn(t)
    return key.includes(q) || title.includes(q) || (byNumber && !!key.split('-').pop()?.startsWith(digits))
  }
}

function labelMode(f: Filters): 'any' | 'all' {
  return new Set(f.labels).size > 1 ? f.labelMode : 'any'
}

/** The milestones a ticket counts for: `''` when it is in none. */
export const milestonesOf = (t: Summary): readonly string[] => (t.milestone_ids.length ? t.milestone_ids : [''])

/** Whether a ticket passes every filter but `skip` (the facet counts skip their own): only what is on is asked of each. */
export function matcher(f: Filters, ctx: MatchContext, skip?: FilterKey): (ticket: Summary) => boolean {
  const asked: ((t: Summary) => boolean)[] = []
  const on = (key: FilterKey & keyof Filters) => skip !== key && f[key].length > 0
  if (on('projects')) asked.push((t) => f.projects.includes(t.project_id ?? ''))
  const finds = skip === 'q' ? null : finder(f.q)
  if (finds) asked.push(finds)
  if (f.labels.length > 0 && (skip !== 'labels' || labelMode(f) === 'all')) {
    const all = labelMode(f) === 'all'
    asked.push((t) => {
      const has = (label: string) => t.labels.includes(label)
      return all ? f.labels.every(has) : f.labels.some(has)
    })
  }
  if (on('assignees')) asked.push((t) => f.assignees.includes(t.assignee ?? ''))
  if (on('priorities')) asked.push((t) => f.priorities.includes(t.priority))
  if (on('releases')) asked.push((t) => f.releases.includes(t.release_id ?? ''))
  if (on('milestones')) asked.push((t) => milestonesOf(t).some((m) => f.milestones.includes(m)))
  const since = skip === 'updated' ? null : updatedSince(f.updated, ctx)
  if (since !== null) asked.push((t) => updatedAfter(t, f.updated, since, ctx))
  return (ticket) => asked.every((passes) => passes(ticket))
}
export const matches = (ticket: Summary, f: Filters, ctx: MatchContext, skip?: FilterKey): boolean =>
  matcher(f, ctx, skip)(ticket)

/** How many tickets each option would keep, given the other filters: the count beside each chip. */
export function facetCounts(
  tickets: readonly Summary[],
  f: Filters,
  ctx: MatchContext,
  key: FacetKey,
): Map<string, number> {
  const counts = new Map<string, number>()
  const bump = (value: string) => counts.set(value, (counts.get(value) ?? 0) + 1)
  const passes = matcher(f, ctx, key)
  for (const ticket of tickets) {
    if (!passes(ticket)) continue
    if (key === 'labels') new Set(ticket.labels).forEach(bump)
    else if (key === 'assignees') bump(ticket.assignee ?? '')
    else if (key === 'priorities') bump(ticket.priority)
    else if (key === 'projects') bump(ticket.project_id ?? '')
    else if (key === 'releases') bump(ticket.release_id ?? '')
    else if (key === 'milestones') milestonesOf(ticket).forEach(bump)
    else {
      for (const window of UPDATED_WINDOWS) {
        const since = updatedSince(window.id, ctx)
        if (since === null ? window.id === 'any' : updatedAfter(ticket, window.id, since, ctx)) bump(window.id)
      }
    }
  }
  return counts
}

/** Every label on the board, most used first. */
export function allLabels(tickets: readonly Summary[]): string[] {
  const counts = new Map<string, number>()
  for (const ticket of tickets) for (const label of ticket.labels) counts.set(label, (counts.get(label) ?? 0) + 1)
  return [...counts.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)).map(([l]) => l)
}

export function isEmpty(f: Filters): boolean {
  return (
    !f.q.trim() &&
    f.updated === 'any' &&
    !f.labels.length &&
    !f.assignees.length &&
    !f.priorities.length &&
    !f.projects.length &&
    !f.releases.length &&
    !f.milestones.length
  )
}

/** The filters besides the one project the header names (several projects are a filter like any other). */
export const withoutScope = (f: Filters): Filters => (f.projects.length === 1 ? { ...f, projects: [] } : f)

/** How many filters are on (the text counts as one). */
export function activeCount(f: Filters): number {
  return (
    (f.q.trim() ? 1 : 0) +
    (f.updated === 'any' ? 0 : 1) +
    f.labels.length +
    f.assignees.length +
    f.priorities.length +
    f.projects.length +
    f.releases.length +
    f.milestones.length
  )
}

/** Read stored filters defensively: storage may hold an older shape or garbage. */
export function coerceFilters(value: unknown): Filters {
  const v = (value && typeof value === 'object' ? value : {}) as Partial<Record<keyof Filters, unknown>>
  const strings = (x: unknown) => (Array.isArray(x) ? x.filter((s): s is string => typeof s === 'string') : [])
  return {
    q: typeof v.q === 'string' ? v.q : '',
    labels: strings(v.labels),
    labelMode: v.labelMode === 'all' ? 'all' : 'any',
    assignees: strings(v.assignees),
    priorities: strings(v.priorities),
    updated: UPDATED_WINDOWS.some((w) => w.id === v.updated) ? (v.updated as UpdatedWindow) : 'any',
    projects: strings(v.projects),
    releases: strings(v.releases),
    milestones: strings(v.milestones),
  }
}

/** `values` with `value` added, or taken out when it is there. */
export function toggled(values: readonly string[], value: string): string[] {
  return values.includes(value) ? values.filter((v) => v !== value) : [...values, value]
}

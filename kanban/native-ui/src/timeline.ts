/**
 * When everything lands, in the shapes a Timeline and a Spine draw and in
 * words: the stretch of time on screen, a lane for each project or milestone,
 * what is due next and the sentence over it all. Every date comes from the
 * worker's answer. Pure: no `iii`.
 */

import type { Face, SentencePart, TimelineSpan, TimelineSpanTrack } from '@iii-dev/native-ui'
import { type Day, dateOf, weekdayOf } from './days'
import { plural } from './format'
import type { Milestone, ProjectRow } from './overview'
import {
  endWords,
  hueOfProject,
  MOST_BLOCKS,
  milestoneHealth,
  milestoneWords,
  offWords,
  partsOf,
  percentOf,
  projectHealth,
  type When,
} from './progress'

/** How much of the time is on screen. */
export type Span = 'month' | 'quarter'

export interface Axis {
  /** Epoch ms. */
  from: number
  to: number
}

/** Weeks before this one and from this one on. */
const WEEKS: Record<Span, [number, number]> = { month: [1, 4], quarter: [5, 8] }

/** Whole weeks around today, from a Monday on: the axis then says Mondays. */
export function axisOf(span: Span, { calendar, today }: When): Axis {
  const monday = today - weekdayOf(today)
  const [before, after] = WEEKS[span]
  return { from: calendar.starts(monday - before * 7), to: calendar.starts(monday + after * 7) }
}

/** A year, to each side: a date typed wrong by a century doesn't squeeze all the others into one line. */
const FAR = 366

/** All of a project, with room after it for the words of the last one. */
export function axisOfProject(milestones: readonly Milestone[], { calendar, today }: When): Axis {
  const days = milestones.flatMap((m) => [
    ...(m.start === null ? [] : [calendar.startsAt(m.start)]),
    ...[m.due, m.lands].flatMap((at) => (at === null ? [] : [calendar.endsAt(at)])),
    ...(m.completed_at === null ? [] : [calendar.day(m.completed_at)]),
  ])
  const near = days.filter((d) => Math.abs(d - today) <= FAR)
  const first = Math.min(today - 7, ...near)
  const last = Math.max(today + 14, ...near)
  const room = Math.max(5, Math.round((last - first) * 0.12))
  return { from: calendar.starts(first - weekdayOf(first)), to: calendar.starts(last + 1 + room) }
}

/** Where a milestone ends on the axis: its due day, or later when that is when it was completed. */
const endOf = (m: Milestone) =>
  m.state === 'completed' ? Math.max(m.due ?? 0, m.completed_at ?? 0) || null : (m.due ?? m.lands)

const seen = (m: Milestone, axis: Axis) =>
  (m.start ?? 0) < axis.to && Math.max(endOf(m) ?? axis.to, m.lands ?? 0) > axis.from

/** The day it lands, told only when that is late: the diamond says the rest. */
function spanOf(m: Milestone, when: When, note: (lands: string, off: number) => string): TimelineSpan {
  const open = m.state !== 'completed'
  const to = endOf(m)
  const late = open && m.lands !== null && (m.off_days ?? 0) > 0
  return {
    id: m.id,
    ...(m.start !== null && { from: m.start }),
    // With no day to end on it goes on from its start.
    ...(to === null ? { open: true } : { to }),
    ...(m.due !== null && { due: m.due }),
    ...(late && {
      lands: m.lands as number,
      note: note(endWords(when, m.lands as number), m.off_days as number),
      noteTone: 'attention' as const,
    }),
    a11y: milestoneWords(m, when),
  }
}

/** Every project, a lane each, with its milestones as capsules. */
export function projectTracks(
  projects: readonly ProjectRow[],
  axis: Axis,
  when: When,
  facesOf: (project: string, milestone: string | null) => Face[],
): TimelineSpanTrack[] {
  return projects.map((p) => {
    const health = projectHealth(p)
    const there = p.milestones.filter((m) => seen(m, axis))
    const who = (id: string | null) => {
      const faces = facesOf(p.id, id)
      return faces.length ? { who: faces } : {}
    }
    const next = p.milestones.find((m) => m.start !== null && m.start >= axis.to)
    return {
      id: p.id,
      label: p.name,
      hue: hueOfProject(p),
      end: `${percentOf(p.counts)}%`,
      parts: partsOf(p.counts),
      total: Math.max(1, p.counts.total),
      detail: health.text,
      detailTone: health.tone,
      detailIcon: health.icon,
      ...(p.for_you > 0 && { asks: p.for_you }),
      // Off the axis to the right: say so, or the lane looks forgotten.
      ...(!there.length && next?.start && { note: `${next.name} starts ${dayWords(when, next.start)}` }),
      spans: p.milestones.length
        ? there.map((m) => ({
            ...spanOf(m, when, (lands, off) => `${lands}, ${offWords(off)}`),
            label: m.name,
            detail: `${m.counts.done}/${m.counts.total}`,
            parts: partsOf(m.counts),
            total: Math.max(1, m.counts.total),
            ...who(m.id),
          }))
        : [{ id: '@none', open: true, a11y: health.text, ...who(null) }],
    }
  })
}

/** On how many lines the capsules of a lane stand, those that overlap one under the other, as the host puts them. */
export function linesOf(spans: readonly NonNullable<TimelineSpanTrack['spans']>[number][]): number {
  const ends: number[] = []
  const starts = (s: (typeof spans)[number]) => s.from ?? Number.NEGATIVE_INFINITY
  for (const s of [...spans].sort((a, b) => (starts(a) < starts(b) ? -1 : starts(a) > starts(b) ? 1 : 0))) {
    const free = ends.findIndex((end) => end <= starts(s))
    ends[free < 0 ? ends.length : free] = s.open
      ? Number.POSITIVE_INFINITY
      : Math.max(s.to ?? 0, s.due ?? 0, s.lands ?? 0)
  }
  return Math.max(1, ends.length)
}

/** Those that stand on so many lines, the ones that are over the first to go. */
export function withinLines<T extends NonNullable<TimelineSpanTrack['spans']>[number]>(
  spans: readonly T[],
  lines: number,
  over: (span: T) => boolean,
): T[] {
  const kept = new Set<T>()
  for (const span of [...spans.filter((s) => !over(s)), ...spans.filter(over)])
    if (linesOf([...kept, span]) <= lines) kept.add(span)
  return spans.filter((s) => kept.has(s))
}

const dayWords = (when: When, at: number) => dateOf(when.calendar.startsAt(at), when.today)

/** One project, a lane for each milestone, with a block for each ticket while they can be told apart. */
export function milestoneTracks(
  p: ProjectRow,
  when: When,
  faceOf: (ticket: string) => Face | undefined,
): TimelineSpanTrack[] {
  return p.milestones.map((m) => {
    const health = milestoneHealth(m, when)
    const tickets = m.tickets?.length && m.tickets.length <= MOST_BLOCKS ? m.tickets : null
    return {
      id: m.id,
      ...(m.n > 0 && m.n < 1000 && { n: m.n }),
      label: m.name,
      hue: hueOfProject(p),
      lead: `${m.counts.done} of ${m.counts.total}`,
      detail: health.text,
      detailTone: health.tone,
      detailIcon: health.icon,
      spans: [
        {
          ...spanOf(m, when, (lands) => `Lands ${lands}`),
          ...(tickets
            ? {
                items: tickets.map((t) => {
                  const who = t.live ? faceOf(t.id) : undefined
                  return {
                    id: t.id,
                    state: t.stage,
                    label: t.title,
                    ...(t.ask && { ask: true }),
                    ...(t.live && { live: true }),
                    ...(who && { who }),
                  }
                }),
              }
            : { parts: partsOf(m.counts), total: Math.max(1, m.counts.total) }),
        },
      ],
    }
  })
}

// ── What is next ────────────────────────────────────────────────────────────

export interface Next {
  project: ProjectRow
  milestone: Milestone
  /** The day it is due, else the one it lands; null when it has neither. */
  day: Day | null
}

/** Every open milestone, the ones with a day first, by that day. */
export function nextOf(projects: readonly ProjectRow[], { calendar }: When): Next[] {
  const all = projects.flatMap((project) =>
    project.milestones
      .filter((m) => m.state !== 'completed')
      .map((milestone): Next => {
        const at = milestone.due ?? milestone.lands
        return { project, milestone, day: at === null ? null : calendar.endsAt(at) }
      }),
  )
  const far = Number.MAX_SAFE_INTEGER
  return all.sort((a, b) => (a.day ?? far) - (b.day ?? far))
}

/** `5 days left`, in the two sizes a tile says it. */
export function leftWords(day: Day, today: Day): [string, string] {
  const n = day - today
  if (n === 0) return ['Today', '']
  return [String(Math.abs(n)), n > 0 ? `${n === 1 ? 'day' : 'days'} left` : `${n === -1 ? 'day' : 'days'} ago`]
}
/** The same under a date: `5 days`, `today`, `3 days ago`. */
export function awayWords(day: Day, today: Day): string {
  const n = day - today
  return n === 0 ? 'today' : n > 0 ? plural(n, 'day') : `${plural(-n, 'day')} ago`
}

const NUMBERS = 'No One Two Three Four Five Six Seven Eight Nine Ten Eleven Twelve'.split(' ')
const workWords = (n: number) =>
  n ? `${NUMBERS[n] ?? n} ${n === 1 ? 'agent is' : 'agents are'} working.` : 'Nobody is at work now.'

export interface Headline {
  title: string
  parts: SentencePart[]
}

const SOON = 7
const NAMED = 3

/** What there is to say of all of them: what is due, what of it is late, and who works. */
export function headline(projects: readonly ProjectRow[], working: number, when: When): Headline {
  const { today } = when
  const next = nextOf(projects, when)
  const dated = next.filter((n): n is Next & { day: Day } => n.milestone.due !== null && n.day !== null)
  const over = dated.filter((n) => n.day < today)
  const soon = dated.filter((n) => n.day >= today && n.day <= today + SOON)
  const are = (n: number, end: string) => `${plural(n, 'milestone')} ${n === 1 ? 'is' : 'are'} ${end}`
  const title = soon.length
    ? are(soon.length, `due in the next ${SOON} days`)
    : over.length
      ? are(over.length, `past the day ${over.length === 1 ? 'it was' : 'they were'} due`)
      : dated.length
        ? `${dated[0].milestone.name} is due next, on ${dateOf(dated[0].day, today)}`
        : next.length
          ? 'No milestone has a due date yet'
          : projects.some((p) => p.milestones.length)
            ? 'Every milestone is completed'
            : 'No milestones yet'
  const about = soon.length || over.length ? [...over, ...soon] : dated.slice(0, 1)
  const late = about
    .filter((n) => (n.milestone.off_days ?? 0) > 0 && n.milestone.lands !== null)
    .sort((a, b) => (b.milestone.off_days as number) - (a.milestone.off_days as number))
  const known = about.length > 0 && about.every((n) => n.milestone.off_days !== null)
  const parts: SentencePart[] = []
  late.slice(0, NAMED).forEach(({ milestone: m }, i, all) => {
    parts.push({ text: m.name, tone: 'attention' })
    const end = i === all.length - 1 ? '.' : ','
    parts.push(i ? `${m.off_days}${end}` : `lands ${offWords(m.off_days as number)}${end}`)
  })
  if (!late.length && known) parts.push(about.length === 1 ? 'It lands in time.' : 'All of them land in time.')
  if (!next.length && !projects.some((p) => p.milestones.length))
    parts.push('A milestone is a few tickets and the day they should be done.')
  parts.push(workWords(working))
  return { title, parts }
}

/** `Webhooks v2 lands on Jan 9`, and `4 days late, with 4 agents. 24 of 44 tickets are done.` */
export function projectHeadline(p: ProjectRow, when: When): Headline {
  const { code } = p.state
  const health = projectHealth(p)
  const count = `${p.counts.done} of ${plural(p.counts.total, 'ticket')} ${p.counts.total === 1 ? 'is' : 'are'} done.`
  if (code === 'done') return { title: `${p.name} is done`, parts: [count] }
  const title = p.lands ? `${p.name} lands on ${endWords(when, p.lands.at)}` : `${p.name} has no date yet`
  const agents = p.lands && p.limit ? `, with ${plural(p.limit, 'agent')}.` : '.'
  return {
    title,
    parts: [
      { text: health.text, ...(health.tone !== 'muted' && { tone: health.tone }) },
      agents,
      ...(p.counts.total ? [count] : []),
    ],
  }
}

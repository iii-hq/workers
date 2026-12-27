/** What the worker answers, read entry by entry: one bad entry is left out, never the whole list. */

import type { JsonObject } from '@iii-dev/native-ui'
import { type Clock, UTC } from './time'

export const STATUSES = ['new', 'investigating', 'diagnosed', 'resolved', 'regressed', 'ignored'] as const
export type Status = (typeof STATUSES)[number]

/** How long a silence lasts. */
export type Rule = { kind: 'forever' } | { kind: 'occurrences'; count: number } | { kind: 'version_change' }

export type Confidence = 'high' | 'medium' | 'low'

/** The cause in short, as the list carries it. */
export interface Brief {
  investigationId: string
  at: number
  summary: string
  category: string
  confidence: Confidence
  hasFix: boolean
  /** The problems the agent says have the same cause. */
  related: readonly string[]
}

export interface Problem {
  id: string
  title: string
  worker: string
  fn: string | null
  status: Status
  /** false: closed tabs, bad arguments and the like, which the worker keeps apart. */
  relevant: boolean
  count: number
  first: number
  last: number
  version: string | null
  firstVersion: string | null
  /** When it came back after it was closed or its silence ended. */
  backAt: number | null
  closedAt: number | null
  closedOn: string | null
  /** Closed only until another version of its worker runs. */
  untilVersion: boolean
  rule: Rule | null
  /** Where the silence counts from. */
  from: { count: number; version: string | null } | null
  hasCause: boolean
  brief: Brief | null
  link: { url: string; title: string; at: number } | null
}

export const LOOK_STATUSES = ['running', 'completed', 'failed', 'cancelled', 'open'] as const
export type LookStatus = (typeof LOOK_STATUSES)[number]

/** One time an agent looked into a problem. */
export interface Look {
  id: string
  problemId: string
  errorId: string
  sessionId: string
  status: LookStatus
  error: string | null
  repository: string | null
  checkout: string | null
  /** False when it had no code to read; with a repository, because the harness is too old to keep an agent in it. */
  readsCode: boolean
  startedAt: number
  endedAt: number | null
  tookMs: number | null
  /** It runs, and stands still until somebody answers in its conversation. */
  asks: boolean
}

export interface Evidence {
  kind: 'code' | 'trace' | 'log'
  path: string | null
  line: number | null
  spanId: string | null
  excerpt: string
  why: string
}

export interface Cause {
  investigationId: string
  sessionId: string
  at: number
  summary: string
  category: string
  confidence: Confidence
  text: string
  evidence: readonly Evidence[]
  fix: { text: string; files: readonly string[]; risk: 'low' | 'medium' | 'high'; steps: readonly string[] } | null
  missing: readonly string[]
  related: readonly string[]
}

/** One error of a problem. */
export interface Occurrence {
  id: string
  at: number
  source: string
  traceId: string | null
  sessionId: string | null
  version: string | null
  message: string
  /** There is more of the message: a list carries its beginning. */
  cut: boolean
  /** Its spans and its log are kept. */
  whole: boolean
}

export interface Details {
  problem: Problem
  message: string
  /** The problem that counts its errors now: the two read the same since a secret went from this one. */
  sameAs: string | null
  latest: Occurrence | null
  cause: Cause | null
  look: Look | null
}

export interface Move {
  id: string
  from: Status | null
  to: Status
  reason: string | null
  actor: string
  /** An agent asked for it, and a person approved that. */
  approved: boolean
  at: number
}

export interface Hours {
  problemId: string
  /** Oldest first, only the hours with errors. */
  hours: readonly { at: number; count: number }[]
  /** The moment of each error, oldest first; null when there are too many of them. */
  times: readonly number[] | null
}

export interface Activity {
  clock: Clock
  from: number
  to: number
  byProblem: ReadonlyMap<string, Hours>
}

export interface Health {
  on: boolean
  traces: boolean
  logs: boolean
  /** Since when it reads without a break; null while it does not, or when it did not say. */
  since: number | null
  read: number
  hidden: number
  /** Errors it knows it did not keep; null when it did not count them. */
  lost: number | null
  /** Since when it loses some, and when it lost the last. */
  lostSince: number | null
  lostLast: number | null
  /** Seen, and not read yet. */
  waiting: number
  /** Since when the queue takes nothing: what fails waits in memory. */
  stuckSince: number | null
  pausedUntil: number | null
  /** It takes secrets out of what is stored, and what fails now waits for that. */
  cleaning: boolean
  repositories: readonly { id: string; exists: boolean; workers: readonly string[] }[]
  unread: readonly string[]
  /** Since when it reads the errors of a worker that it was told to ignore before. */
  heard: ReadonlyMap<string, number>
  problem: string | null
}

export interface Span {
  id: string
  parent: string | null
  name: string
  worker: string
  fn: string | null
  from: number
  to: number
  failed: boolean
  said: string | null
  depth: number
  attributes: JsonObject
}

export interface Bundle {
  worker: string
  version: string | null
  originId: string
  spans: readonly Span[]
  logs: readonly { at: number; level: string; text: string; spanId: string | null }[]
  /** Fields of the span that failed and of its trace. */
  fields: JsonObject
  cut: boolean
}

type Bag = Record<string, unknown>

export const obj = (v: unknown): Bag | null => (v && typeof v === 'object' && !Array.isArray(v) ? (v as Bag) : null)
export const str = (v: unknown): string | null => (typeof v === 'string' && v !== '' ? v : null)
export const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null)
export const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : [])
const texts = (v: unknown): string[] => list(v).filter((t): t is string => typeof t === 'string' && t.trim() !== '')
const among = <T extends string>(v: unknown, all: readonly T[]): T | null => all.find((x) => x === v) ?? null
const each = <T>(v: unknown, read: (o: Bag) => T | null): T[] =>
  list(v).flatMap((e) => {
    const o = obj(e)
    const one = o && read(o)
    return one ? [one] : []
  })
const level = (v: unknown): 'low' | 'medium' | 'high' => among(v, ['low', 'medium', 'high'] as const) ?? 'low'

export function readClock(v: unknown): Clock {
  const o = obj(v)
  const timezone = str(o?.timezone)
  const offsets = each(o?.offsets, (e) => {
    const from = num(e.from)
    const seconds = num(e.seconds)
    return from === null || seconds === null ? null : { from, seconds }
  })
  if (!timezone || !offsets.length) return UTC
  return { timezone, now: num(o?.now) ?? 0, offsets }
}

function readRule(v: unknown): Rule | null {
  const o = obj(v)
  if (o?.kind === 'forever' || o?.kind === 'version_change') return { kind: o.kind }
  const count = num(o?.count)
  return o?.kind === 'occurrences' && count ? { kind: 'occurrences', count } : null
}

function readBrief(v: unknown): Brief | null {
  const o = obj(v)
  const summary = str(o?.summary)
  if (!o || !summary) return null
  return {
    investigationId: str(o.investigation_id) ?? '',
    at: num(o.created_ms) ?? 0,
    summary,
    category: str(o.category) ?? 'unknown',
    confidence: level(o.confidence),
    hasFix: o.has_fix === true,
    related: texts(o.related_groups),
  }
}

const TIME = '(?:<n>-<n>-<n>[T ]<n>:<n>(?::<n>)?Z?)'
const PLACE = '(?:<id>|<hex>|<n>\\.<n>:<n>|<n>-<n>-<n>|<n>:<n>:<n>Z?)'
/**
 * The exception's type, then what says nothing masked: moments (a date with
 * its time), and addresses, ids, dates and hours that a sign sets apart from
 * what follows. A number stays, and any of them in the sentence:
 * `<n> seconds without an answer`, `<n>-<n>-<n> is not a valid date`.
 */
const PREAMBLE = new RegExp(
  `^((?:[^\\s:<\\[(][^\\s:]*(?:::[^\\s:]+)*: )?)(?:[\\[(]?${TIME}[\\])]?[\\s:;,|-]+|[\\[(]${PLACE}[\\])][\\s:;,|-]+|${PLACE}\\s*[:;,|-]\\s+)+`,
)

/** The longest title the worker keeps: one as long as that was cut, in the middle of a word or of a mark. */
const TITLE_CHARS = 120

/** The longest that a cut leaves out to end at a word: more is a language without spaces, or one long name. */
const WORD_CHARS = 24

/** Cut at a word where there is one. */
function shorten(text: string, max: number): string {
  // A character takes two places at most: the rest of a long text is not looked at.
  const chars = [...text.slice(0, 2 * max + 2)]
  if (chars.length <= max) return text
  const head = chars.slice(0, max).join('')
  const last = /\s(\S*)$/.exec(head)
  const torn = last && !/\s/.test(chars[max]) && [...last[1]].length <= WORD_CHARS
  return `${(torn ? head.slice(0, last.index) : head).replace(/[\s,:;.…]+$/, '')}…`
}

/**
 * A group's title as a person reads it. The worker writes `<n>` or `<id>`
 * where the errors of the group differ, and `[redacted:…]` where a secret was,
 * and puts the exception's type in front, which says nothing when it is only
 * `Error`. The worker names its conversations by the same rule (`readable`).
 */
export function titleText(title: string): string {
  const said = shorten(title, TITLE_CHARS - 1)
    .replace(/(?:<[a-z]*|\[[a-z_:]*)…$/, '…')
    .replace(/^Error: /, '')
  const at = PREAMBLE.exec(said)
  return (
    (at && at[0].length < said.length ? at[1] + said.slice(at[0].length) : said)
      .replace(/<(?:n|id|hex|path|str)>|\[redacted:[^\]\s]*\]/g, '…')
      .replace(/…(?:[\s.,:;/-]*…)+/g, '…')
      .trim() || 'An error without a message'
  )
}

export function readProblem(v: unknown): Problem | null {
  const o = obj(v)
  const id = str(o?.id)
  const status = among(o?.status, STATUSES)
  if (!o || !id || !status) return null
  const from = obj(o.ignore_baseline)
  const link = obj(o.link)
  const url = str(link?.url)
  return {
    id,
    title: titleText(str(o.title) ?? ''),
    worker: str(o.service_name) ?? 'unknown',
    fn: str(o.function_id),
    status,
    relevant: o.relevant !== false,
    count: num(o.occurrence_count) ?? 0,
    first: num(o.first_seen_ms) ?? 0,
    last: num(o.last_seen_ms) ?? 0,
    version: str(o.last_version),
    firstVersion: str(o.first_version),
    backAt: num(o.regressed_at_ms),
    closedAt: num(o.resolved_at_ms),
    closedOn: str(o.resolved_version),
    untilVersion: o.resolve_until_version_change === true,
    rule: readRule(o.ignore_rule),
    from: from && { count: num(from.occurrence_count) ?? 0, version: str(from.worker_version) },
    hasCause: o.has_diagnosis === true,
    brief: readBrief(o.diagnosis),
    link: url ? { url, title: str(link?.title) ?? url, at: num(link?.at_ms) ?? 0 } : null,
  }
}

export function readProblems(v: unknown): { problems: Problem[]; total: number } {
  const o = obj(v)
  const problems = each(o?.groups, readProblem)
  return { problems, total: num(o?.total) ?? problems.length }
}

export function readLook(v: unknown): Look | null {
  const o = obj(v)
  const id = str(o?.id)
  const problemId = str(o?.group_id)
  const status = among(o?.status, LOOK_STATUSES)
  if (!o || !id || !problemId || !status) return null
  const startedAt = num(o.created_ms) ?? 0
  const endedAt = num(o.finished_ms)
  return {
    id,
    problemId,
    errorId: str(o.occurrence_id) ?? '',
    sessionId: str(o.session_id) ?? '',
    status,
    error: str(o.error),
    repository: str(o.repository_id),
    checkout: str(o.checkout_ref),
    // A worker that doesn't say gave the code of any repository it named.
    readsCode: o.reads_code !== false && str(o.repository_id) !== null,
    startedAt,
    endedAt,
    tookMs: num(o.duration_ms) ?? (endedAt === null ? null : Math.max(0, endedAt - startedAt)),
    asks: o.awaits_person === true,
  }
}

export function readLooks(v: unknown): { looks: Look[]; total: number } {
  const o = obj(v)
  const looks = each(o?.investigations, readLook)
  return { looks, total: num(o?.total) ?? looks.length }
}

function readCause(v: unknown): Cause | null {
  const o = obj(v)
  const d = obj(o?.diagnosis)
  const summary = str(d?.summary)
  // One that did not validate has nothing a person should read as a cause.
  if (!o || !d || !summary || o.valid === false) return null
  const root = obj(d.root_cause)
  const fix = obj(d.proposed_fix)
  return {
    investigationId: str(o.investigation_id) ?? '',
    sessionId: str(o.session_id) ?? '',
    at: num(o.created_ms) ?? 0,
    summary,
    category: str(d.category) ?? 'unknown',
    confidence: level(d.confidence),
    text: str(root?.description) ?? '',
    evidence: each(root?.evidence, (e) => {
      const kind = among(e.kind, ['code', 'trace', 'log'] as const)
      return (
        kind && {
          kind,
          path: str(e.path),
          line: num(e.line),
          spanId: str(e.span_id),
          excerpt: str(e.excerpt) ?? '',
          why: str(e.why) ?? '',
        }
      )
    }),
    fix: fix && {
      text: str(fix.description) ?? '',
      files: texts(fix.files),
      risk: level(fix.risk),
      steps: texts(fix.steps),
    },
    missing: texts(d.missing_evidence),
    related: texts(d.related_groups),
  }
}

export function readOccurrence(v: unknown): Occurrence | null {
  const o = obj(v)
  const id = str(o?.id)
  const at = num(o?.at_ms)
  if (!o || !id || at === null) return null
  return {
    id,
    at,
    source: str(o.source) ?? '',
    traceId: str(o.trace_id),
    sessionId: str(o.session_id),
    version: str(o.worker_version),
    message: str(o.message) ?? 'It said nothing',
    cut: o.message_cut === true,
    whole: o.has_evidence === true,
  }
}

export function readOccurrences(v: unknown): { errors: Occurrence[]; total: number } {
  const o = obj(v)
  const errors = each(o?.occurrences, readOccurrence)
  return { errors, total: num(o?.total) ?? errors.length }
}

export function readDetails(v: unknown): Details | null {
  const o = obj(v)
  const problem = readProblem(o?.group)
  if (!o || !problem) return null
  return {
    problem,
    message: str(o.message_sample) ?? '',
    sameAs: str(o.same_as),
    latest: readOccurrence(o.latest_occurrence),
    cause: readCause(o.diagnosis),
    look: readLook(o.active_investigation) ?? readLook(o.latest_investigation),
  }
}

export function readMoves(v: unknown): { moves: Move[]; total: number } {
  const o = obj(v)
  const moves = each(o?.transitions, (m): Move | null => {
    const id = str(m.id)
    const to = among(m.to_status, STATUSES)
    const at = num(m.at_ms)
    if (!id || !to || at === null) return null
    return {
      id,
      from: among(m.from_status, STATUSES),
      to,
      reason: str(m.reason),
      actor: str(m.actor) ?? '',
      approved: m.approved_by_person === true,
      at,
    }
  })
  return { moves, total: num(o?.total) ?? moves.length }
}

/** The notes of a look, oldest first. */
export const readNotes = (v: unknown): { at: number; text: string }[] =>
  each(obj(v)?.notes, (o) => {
    const text = str(o.text)
    return text ? { at: num(o.at_ms) ?? 0, text } : null
  })

/** Moments, oldest first, as they come: put in order only when they are not. */
function inOrder(v: readonly unknown[]): number[] {
  const times = v.filter((t): t is number => num(t) !== null)
  for (let i = 1; i < times.length; i++) if (times[i] < times[i - 1]) return times.sort((a, b) => a - b)
  return times
}

export function readActivity(v: unknown): Activity | null {
  const o = obj(v)
  const from = num(o?.from_ms)
  const to = num(o?.to_ms)
  if (!o || from === null || to === null) return null
  const all = each(o.groups, (g): Hours | null => {
    const problemId = str(g.group_id)
    if (!problemId) return null
    const times = Array.isArray(g.times) && g.times_cut !== true ? inOrder(g.times) : null
    return {
      problemId,
      hours: each(g.hours, (h) => {
        const at = num(h.at_ms)
        const count = num(h.count)
        return at === null || !count ? null : { at, count }
      }),
      times,
    }
  })
  return { clock: readClock(o.clock), from, to, byProblem: new Map(all.map((h) => [h.problemId, h])) }
}

/**
 * The month with what came since it was read: from where `day` begins, the
 * day's own hours. It is long, and only its end changes.
 */
export function withDay(month: Activity, day: Activity): Activity {
  const byProblem = new Map<string, Hours>()
  for (const [id, old] of month.byProblem) {
    const last = old.hours[old.hours.length - 1]
    byProblem.set(id, !last || last.at < day.from ? old : { ...old, hours: old.hours.filter((h) => h.at < day.from) })
  }
  for (const [id, now] of day.byProblem) {
    const before = byProblem.get(id)
    byProblem.set(id, { problemId: id, hours: [...(before?.hours ?? []), ...now.hours], times: null })
  }
  return { clock: day.clock, from: month.from, to: day.to, byProblem }
}

export function readHealth(v: unknown): Health | null {
  const o = obj(v)
  if (!o) return null
  const [engine, sources, ingest] = [obj(o.engine), obj(o.sources), obj(o.ingest)]
  const n = (key: string) => num(ingest?.[key]) ?? 0
  const traces = sources?.trace === true && engine?.trace_store !== 'disabled'
  const logs = sources?.log === true && engine?.logs !== false
  // An older worker has no sum, and not every loss is in these: none of them is not none.
  const lost = n('lost_before_capture') + n('tick_backlog_dropped') + n('dropped_failed')
  return {
    // With nothing to read it sees nothing, whatever its switch says.
    on: o.enabled === true && (traces || logs),
    traces,
    logs,
    since: num(ingest?.reading_since_ms),
    read: n('processed_total'),
    hidden: n('redactions'),
    lost: num(ingest?.lost_total) ?? (lost || null),
    lostSince: num(ingest?.lost_since_ms),
    lostLast: num(ingest?.lost_last_ms),
    waiting: n('queued') + n('tick_backlog'),
    stuckSince: num(ingest?.queue_down_since_ms),
    pausedUntil: num(ingest?.paused_until),
    cleaning: obj(o.stored)?.failures_wait === true,
    repositories: each(o.repositories, (r) => {
      const id = str(r.id)
      return id ? { id, exists: r.exists === true, workers: texts(r.workers) } : null
    }),
    unread: texts(o.ignore_services),
    heard: new Map(
      Object.entries(obj(ingest?.heard_since_ms) ?? {}).flatMap(([w, at]) =>
        num(at) === null ? [] : [[w, num(at) as number]],
      ),
    ),
    problem: str(o.config_error),
  }
}

const NANO = 1_000_000

export function readBundle(v: unknown): Bundle | null {
  const o = obj(obj(v)?.evidence)
  if (!o) return null
  const origin = str(o.origin_span_id) ?? ''
  const spans = each(o.spans, (s): (Span & { events: Bag[] }) | null => {
    const id = str(s.span_id)
    const from = num(s.start_time_unix_nano)
    if (!id || from === null) return null
    return {
      id,
      parent: str(s.parent_span_id),
      name: str(s.name) ?? 'A call',
      worker: str(s.service_name) ?? '',
      fn: str(s.function_id),
      from: from / NANO,
      to: (num(s.end_time_unix_nano) ?? from) / NANO,
      failed: /error/i.test(str(s.status) ?? ''),
      said: str(s.status_description),
      depth: num(s.depth) ?? 0,
      attributes: (obj(s.attributes) ?? {}) as JsonObject,
      events: each(s.events, (e) => e),
    }
  })
  const failed = spans.find((s) => s.id === origin) ?? spans.find((s) => s.failed)
  const cut = obj(o.truncated)
  return {
    worker: str(obj(o.worker)?.service_name) ?? '',
    version: str(obj(o.worker)?.version),
    originId: origin,
    spans: spans.map(({ events: _, ...span }) => span),
    logs: each(o.logs, (l) => {
      const text = str(l.body)
      const at = num(l.timestamp_unix_nano)
      return text && at !== null
        ? { at: at / NANO, level: str(l.severity_text) ?? '', text, spanId: str(l.span_id) }
        : null
    }),
    fields: { ...((obj(o.trace_tags) ?? {}) as JsonObject), ...(failed?.attributes ?? {}) },
    cut: Object.values(cut ?? {}).some((n) => (num(n) ?? 0) > 0),
  }
}

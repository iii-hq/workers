import { formatDateTime, getDateTimeFormat } from '@iii-dev/console-ui/format'
import { withoutSecrets } from '@/lib/without-secrets'
/**
 * The background shells and monitors of a conversation (chat harnesses H26):
 * Claude Code's `run_in_background` Bash calls and its Monitor tool, as the
 * conversation's harness reports them through `<harness>::background::*`
 * (the wire acp-client 0.1.9 had; the workers spec, H26). The wire is
 * snake_case and comes from another worker, so every reader here is
 * defensive: a field of the wrong type is dropped, an item without its
 * identity is skipped.
 */

/** The four functions a harness with background work registers, after its id. */
export const BACKGROUND_FUNCTION_SUFFIXES = {
  list: '::background::list',
  read: '::background::read',
  stop: '::background::stop',
  onChanged: '::background::on-changed',
} as const

/** A harness's background functions: `claude-code::background::list`, … */
export interface BackgroundFunctions {
  list: string
  read: string
  stop: string
  onChanged: string
}

/** The ids of `harnessId`'s background functions (H26 §1). */
export function backgroundFunctions(harnessId: string): BackgroundFunctions {
  return {
    list: `${harnessId}${BACKGROUND_FUNCTION_SUFFIXES.list}`,
    read: `${harnessId}${BACKGROUND_FUNCTION_SUFFIXES.read}`,
    stop: `${harnessId}${BACKGROUND_FUNCTION_SUFFIXES.stop}`,
    onChanged: `${harnessId}${BACKGROUND_FUNCTION_SUFFIXES.onChanged}`,
  }
}

/**
 * The harness whose background work a conversation shows, or null (no tray,
 * chips or cards): its catalogue row declares `capabilities.background`, and
 * the engine has all four of its functions (the tray calls `list`, `read` and
 * `stop` and observes `on-changed`; internal, so only the `include_internal`
 * catalogue, `useChatCapabilities().backgroundHarnesses`, lists them).
 */
export function backgroundHarness(
  harness: { id: string; capabilities: { background: boolean } } | null,
  backgroundHarnesses: readonly string[],
): string | null {
  if (!harness?.capabilities.background) return null
  return backgroundHarnesses.includes(harness.id) ? harness.id : null
}

/** An ended item stays in the tray this long (§3.2; `list`'s own window). */
export const TRAY_LINGER_MS = 60_000
/** A monitor card keeps at most this many events in memory (the harness keeps 500). */
export const MONITOR_EVENTS_KEPT = 500

export type BackgroundKind = 'shell' | 'monitor'
/** The wire's `stopped_by`: the harness's stop, the agent's TaskStop, the deadline. */
export type StoppedBy = 'user' | 'agent' | 'timeout'
export type BackgroundState =
  | 'running'
  | 'stopping'
  | 'exited'
  | 'stopped'
  | 'lost'

export interface BackgroundItem {
  /** Claude Code's task id (`b…`, `s…` for a WebSocket monitor). */
  id: string
  kind: BackgroundKind
  /** Shell 1, shell 2…, monitor 1: numbered apart per conversation. */
  n: number
  /** The call that started it: the transcript's `function_call` id. */
  toolCallId: string
  /**
   * The iii session whose transcript holds that call: the conversation's,
   * or a sub-agent's (then also `subagentSessionId`).
   */
  transcriptSessionId?: string
  subagentSessionId?: string
  command?: string
  wsUrl?: string
  description?: string
  state: BackgroundState
  /** `exited` only; `null` when Claude Code wrote `unknown`. */
  exitCode?: number | null
  /** `stopped` only: who stopped it, when the worker can tell. */
  stoppedBy?: StoppedBy
  startedAtMs: number
  endedAtMs?: number
  deadlineMs?: number
  stopRequestedAtMs?: number
  lastLine?: string
  /** How much output `read` can serve (a shell). */
  bytes: number
  /**
   * A shell's output generation: up when its output starts over (Claude
   * Code's file replaced or rewritten). The output held so far is then gone:
   * `bytes` and `lastLine` count from the new start.
   */
  outputGen?: number
  /** A monitor's events so far. */
  eventCount?: number
  /**
   * The wire's `rev`: up on every change of the item, never back (not even
   * across a restart). Orders its notices and `list` answers.
   */
  rev?: number
}

export interface MonitorEvent {
  seq: number
  atMs: number
  line: string
  stderr?: boolean
}

export type BackgroundChange = 'added' | 'output' | 'events' | 'state'

/** One `<harness>::background::on-changed` call. */
export interface BackgroundNotice {
  sessionId: string
  change: BackgroundChange
  item: BackgroundItem
  /** A monitor's new events (at most 20). */
  events?: MonitorEvent[]
  /** The last event `seq` of a monitor. */
  next?: number
  /** A stop the agent refused: the item runs again. */
  stopError?: string
  /** The worker's clock when it sent this (W1's `now_ms`). */
  nowMs?: number
}

/** `list`'s answer. */
export interface BackgroundListAnswer {
  items: BackgroundItem[]
  /** Items running again after a stop that failed, and why (`stop_error`). */
  stopErrors: Record<string, string>
  /** The worker's clock when it answered (W1's `now_ms`). */
  nowMs?: number
}

export interface ShellRead {
  from: number
  next: number
  text: string
  more: boolean
  truncated: boolean
  /** The output generation the bytes belong to (see `BackgroundItem`). */
  outputGen?: number
}

export interface MonitorRead {
  events: MonitorEvent[]
  next: number
  more: boolean
  truncated: boolean
}

const STATES = new Set<BackgroundState>([
  'running',
  'stopping',
  'exited',
  'stopped',
  'lost',
])
const CHANGES = new Set<BackgroundChange>([
  'added',
  'output',
  'events',
  'state',
])

function record(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null
}

function text(value: unknown): string | undefined {
  return typeof value === 'string' && value.trim() ? value : undefined
}

function count(value: unknown): number | undefined {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0
    ? value
    : undefined
}

/** One item as `list` and the notices carry it, or `null`. */
export function parseBackgroundItem(raw: unknown): BackgroundItem | null {
  const o = record(raw)
  if (!o) return null
  const id = text(o.id)
  const toolCallId = text(o.tool_call_id)
  const kind = o.kind === 'shell' || o.kind === 'monitor' ? o.kind : null
  const state = STATES.has(o.state as BackgroundState)
    ? (o.state as BackgroundState)
    : null
  const startedAtMs = count(o.started_at_ms)
  if (!id || !toolCallId || !kind || !state || startedAtMs === undefined)
    return null
  const item: BackgroundItem = {
    id,
    kind,
    n: count(o.n) ?? 0,
    toolCallId,
    state,
    startedAtMs,
    bytes: count(o.bytes) ?? 0,
  }
  const rev = count(o.rev)
  if (rev !== undefined) item.rev = rev
  const outputGen = count(o.output_gen)
  if (outputGen !== undefined) item.outputGen = outputGen
  const transcript = text(o.transcript_session_id)
  if (transcript) item.transcriptSessionId = transcript
  const subagent = text(o.subagent_session_id)
  if (subagent) item.subagentSessionId = subagent
  const command = text(o.command)
  if (command) item.command = command
  const wsUrl = text(o.ws_url)
  if (wsUrl) item.wsUrl = wsUrl
  const description = text(o.description)
  if (description) item.description = description
  if (state === 'exited') {
    item.exitCode =
      typeof o.exit_code === 'number' && Number.isInteger(o.exit_code)
        ? o.exit_code
        : null
  }
  if (
    state === 'stopped' &&
    (o.stopped_by === 'user' ||
      o.stopped_by === 'agent' ||
      o.stopped_by === 'timeout')
  )
    item.stoppedBy = o.stopped_by
  const endedAtMs = count(o.ended_at_ms)
  if (endedAtMs !== undefined) item.endedAtMs = endedAtMs
  const deadlineMs = count(o.deadline_ms)
  if (deadlineMs !== undefined) item.deadlineMs = deadlineMs
  const stopAt = count(o.stop_requested_at_ms)
  if (stopAt !== undefined) item.stopRequestedAtMs = stopAt
  if (typeof o.last_line === 'string' && o.last_line.trim())
    item.lastLine = o.last_line
  const events = count(o.event_count)
  if (kind === 'monitor') item.eventCount = events ?? 0
  return item
}

/** `list`'s items, oldest first. */
export function parseBackgroundList(raw: unknown): BackgroundItem[] {
  return parseBackgroundListAnswer(raw).items
}

/** `list`'s whole answer: the items, their stop errors, the worker's clock. */
export function parseBackgroundListAnswer(raw: unknown): BackgroundListAnswer {
  const o = record(raw)
  const answer: BackgroundListAnswer = { items: [], stopErrors: {} }
  const nowMs = count(o?.now_ms)
  if (nowMs !== undefined) answer.nowMs = nowMs
  if (!Array.isArray(o?.items)) return answer
  for (const row of o.items) {
    const item = parseBackgroundItem(row)
    if (!item) continue
    answer.items.push(item)
    const stopError = text(record(row)?.stop_error)
    if (stopError) answer.stopErrors[item.id] = stopError
  }
  return answer
}

export function parseMonitorEvent(raw: unknown): MonitorEvent | null {
  const o = record(raw)
  const seq = count(o?.seq)
  const atMs = count(o?.at_ms)
  if (!o || seq === undefined || atMs === undefined) return null
  if (typeof o.line !== 'string') return null
  return o.stderr === true
    ? { seq, atMs, line: o.line, stderr: true }
    : { seq, atMs, line: o.line }
}

function parseEvents(raw: unknown): MonitorEvent[] {
  if (!Array.isArray(raw)) return []
  return raw
    .map(parseMonitorEvent)
    .filter((event): event is MonitorEvent => event !== null)
}

/** One `on-changed` payload, or `null` for anything else. */
export function parseBackgroundNotice(raw: unknown): BackgroundNotice | null {
  const o = record(raw)
  const sessionId = text(o?.session_id)
  const item = parseBackgroundItem(raw)
  if (!o || !sessionId || !item) return null
  const change = CHANGES.has(o.change as BackgroundChange)
    ? (o.change as BackgroundChange)
    : 'state'
  const notice: BackgroundNotice = { sessionId, change, item }
  const events = parseEvents(o.events)
  if (events.length > 0) notice.events = events
  const next = count(o.next)
  if (next !== undefined) notice.next = next
  const stopError = text(o.stop_error)
  if (stopError) notice.stopError = stopError
  const nowMs = count(o.now_ms)
  if (nowMs !== undefined) notice.nowMs = nowMs
  return notice
}

export function parseShellRead(raw: unknown): ShellRead | null {
  const o = record(raw)
  const from = count(o?.from)
  const next = count(o?.next)
  if (!o || from === undefined || next === undefined) return null
  const read: ShellRead = {
    from,
    next,
    text: typeof o.text === 'string' ? o.text : '',
    more: o.more === true,
    truncated: o.truncated === true,
  }
  const outputGen = count(o.output_gen)
  if (outputGen !== undefined) read.outputGen = outputGen
  return read
}

export function parseMonitorRead(raw: unknown): MonitorRead | null {
  const o = record(raw)
  const next = count(o?.next)
  if (!o || next === undefined) return null
  return {
    events: parseEvents(o.events),
    next,
    more: o.more === true,
    truncated: o.truncated === true,
  }
}

/* ── the model ───────────────────────────────────────────────────────── */

export function isLive(item: Pick<BackgroundItem, 'state'>): boolean {
  return item.state === 'running' || item.state === 'stopping'
}

/**
 * What the tray lists (§3.2): what runs, and what ended in the last minute,
 * oldest first. `now` is the worker's clock as the tab reads it (the store's
 * `now()`: this tab's clock plus the offset from the worker's `now_ms`).
 */
export function trayItems(
  items: readonly BackgroundItem[],
  now: number,
): BackgroundItem[] {
  return items
    .filter(
      (item) =>
        isLive(item) ||
        (item.endedAtMs !== undefined && now - item.endedAtMs < TRAY_LINGER_MS),
    )
    .sort((a, b) => a.startedAtMs - b.startedAtMs || a.n - b.n)
}

function plural(n: number, word: string): string {
  return `${n} ${word}${n === 1 ? '' : 's'}`
}

/** The pill's words: "2 shells · 1 monitor", from what runs. */
export function traySummary(items: readonly BackgroundItem[]): string {
  const live = items.filter(isLive)
  const shells = live.filter((item) => item.kind === 'shell').length
  const monitors = live.length - shells
  const parts: string[] = []
  if (shells > 0) parts.push(plural(shells, 'shell'))
  if (monitors > 0) parts.push(plural(monitors, 'monitor'))
  return parts.join(' · ')
}

/** When the oldest running item started, for the pill's clock. */
export function oldestLiveStart(
  items: readonly BackgroundItem[],
): number | undefined {
  let oldest: number | undefined
  for (const item of items) {
    if (!isLive(item)) continue
    if (oldest === undefined || item.startedAtMs < oldest)
      oldest = item.startedAtMs
  }
  return oldest
}

/** How long something has run, in the console's own words: `4s`, `4m 12s`,
 *  `1h 02m`. */
export function formatClock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000))
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const two = (n: number) => String(n).padStart(2, '0')
  if (h > 0) return `${h}h ${two(m)}m`
  return m > 0 ? `${m}m ${two(total % 60)}s` : `${total}s`
}

/** "shell 2", "monitor 1". */
export function itemName(item: Pick<BackgroundItem, 'kind' | 'n'>): string {
  return item.n > 0 ? `${item.kind} ${item.n}` : item.kind
}

/** The row's title: the description, else the command (§3.2), without its credentials. */
export function itemTitle(item: BackgroundItem): string {
  return withoutSecrets(item.description ?? itemSource(item) ?? itemName(item))
}

/** What it runs, whole: the command, or a WebSocket monitor's address. */
export function itemSource(item: BackgroundItem): string | undefined {
  return item.command ?? item.wsUrl
}

function lasted(item: BackgroundItem): string | null {
  return item.endedAtMs === undefined
    ? null
    : formatClock(Math.round((item.endedAtMs - item.startedAtMs) / 1000) * 1000)
}

/**
 * Who stopped it, as the harness tells (`stopped_by`): "Stopped by you",
 * "Stopped by Claude", "Timed out", else just "Stopped".
 */
export function stoppedWords(item: Pick<BackgroundItem, 'stoppedBy'>): string {
  switch (item.stoppedBy) {
    case 'user':
      return 'Stopped by you'
    case 'agent':
      return 'Stopped by Claude'
    case 'timeout':
      return 'Timed out'
    default:
      return 'Stopped'
  }
}

/** How an ended item ended, in a word or two: "Exited 1", "Stopped by you",
 *  "Lost". `null` while it runs. */
function endedWords(item: BackgroundItem): string | null {
  switch (item.state) {
    case 'running':
    case 'stopping':
      return null
    case 'exited':
      return item.kind === 'monitor'
        ? 'Ended'
        : item.exitCode === null || item.exitCode === undefined
          ? 'Exited'
          : `Exited ${item.exitCode}`
    case 'stopped':
      return stoppedWords(item)
    case 'lost':
      return 'Lost'
  }
}

/**
 * How an ended shell ended, and how long it ran: "Exited 0 · 4m 00s",
 * "Exited 1", "Stopped by you · 4m 00s", "Lost". `null` while it runs.
 */
export function itemOutcome(item: BackgroundItem): string | null {
  const words = endedWords(item)
  const span = item.state === 'lost' ? null : lasted(item)
  return words && span ? `${words} · ${span}` : words
}

/** A monitor that ended, folded (§4.3): "Ended · 34 events · 12m 04s". */
export function monitorOutcome(item: BackgroundItem): string | null {
  const words = endedWords(item)
  if (!words) return null
  return [words, plural(item.eventCount ?? 0, 'event'), lasted(item)]
    .filter(Boolean)
    .join(' · ')
}

/** An opened item's line: how it stands, then which one it is, what it saw
 *  and for how long ("Running", "shell 1 · 4m 12s"). */
export function itemStatus(
  item: BackgroundItem,
  now: number,
): { state: string; facts: string } {
  const live = isLive(item)
  return {
    state:
      endedWords(item) ??
      (item.state === 'stopping'
        ? 'Stopping'
        : item.kind === 'monitor'
          ? 'Monitoring'
          : 'Running'),
    facts: [
      itemName(item),
      item.kind === 'monitor' ? plural(item.eventCount ?? 0, 'event') : null,
      live
        ? formatClock(now - item.startedAtMs)
        : item.state === 'lost'
          ? null
          : lasted(item),
    ]
      .filter(Boolean)
      .join(' · '),
  }
}

/** What just ended, in the list: "Exited 1 · 20s ago". */
export function endedLine(item: BackgroundItem, now: number): string {
  const words = endedWords(item) ?? ''
  return item.endedAtMs === undefined
    ? words
    : `${words} · ${formatClock(now - item.endedAtMs)} ago`
}

export type ItemTone = 'live' | 'stopping' | 'ended' | 'alert'

/**
 * The status tone (acp-agents W2-P22): green only while it runs (the
 * header's online green, pulsing); red for what went wrong (a nonzero exit,
 * lost); everything else neutral: "Stopping" (muted, pulsing), a finished
 * "Exited 0", stopped, an unknown exit code.
 */
export function itemTone(item: BackgroundItem): ItemTone {
  switch (item.state) {
    case 'running':
      return 'live'
    case 'stopping':
      return 'stopping'
    case 'exited':
      return typeof item.exitCode === 'number' && item.exitCode !== 0
        ? 'alert'
        : 'ended'
    case 'stopped':
      return 'ended'
    case 'lost':
      return 'alert'
  }
}

/**
 * The chip on the call that started it (§3.4): "Running in background ·
 * shell 2" while it runs, then how it ended.
 */
export function chipLabel(item: BackgroundItem): string {
  if (item.state === 'stopping') return `Stopping · ${itemName(item)}`
  if (item.state === 'running') {
    return item.kind === 'monitor'
      ? `Monitoring · ${plural(item.eventCount ?? 0, 'event')}`
      : `Running in background · ${itemName(item)}`
  }
  return item.kind === 'monitor'
    ? (monitorOutcome(item) ?? '')
    : (itemOutcome(item) ?? '')
}

/** The second line of what runs: what it runs, or the last line a monitor
 *  saw, then for how long. Without the command's credentials. */
export function liveLine(item: BackgroundItem, now: number): string {
  const clock = formatClock(now - item.startedAtMs)
  if (item.state === 'stopping') return `Stopping · ${clock}`
  const what =
    item.kind === 'monitor'
      ? (item.lastLine ?? plural(item.eventCount ?? 0, 'event'))
      : withoutSecrets(itemSource(item) ?? itemName(item))
  return `${what} · ${clock}`
}

/**
 * A shell's output as a terminal shows it after carriage returns: on each
 * line, only what the last `\r` began (a progress bar's latest frame). A
 * `\r` right before the newline (CRLF) ends the line as `\n` does.
 */
export function collapseCarriageReturns(text: string): string {
  if (!text.includes('\r')) return text
  return text
    .split('\n')
    .map((line) => {
      if (!line.includes('\r')) return line
      const frames = line.split('\r')
      for (let i = frames.length - 1; i >= 0; i -= 1)
        if (frames[i] !== '') return frames[i]
      return ''
    })
    .join('\n')
}

/**
 * Why a stop failed, as the worker said it: without the transport's
 * "handler error: " (or its code) in front, so the row reads "Couldn't stop
 * it: <reason>", as the apps do.
 */
export function stopReason(message: string): string {
  return message
    .replace(/^(?:invocation_failed:\s*)?handler error:\s*/i, '')
    .trim()
}

/* ── merging ─────────────────────────────────────────────────────────── */

/** `items` with `item` in place of the one with its id (or appended). */
export function upsertItem(
  items: readonly BackgroundItem[],
  item: BackgroundItem,
): BackgroundItem[] {
  const index = items.findIndex((existing) => existing.id === item.id)
  if (index < 0) return [...items, item]
  const next = items.slice()
  next[index] = item
  return next
}

/** Ended: `exited`, `stopped` or `lost`, for good. */
export function isEnded(item: Pick<BackgroundItem, 'state'>): boolean {
  return !isLive(item)
}

/**
 * One notice over the item this tab holds. Notices arrive at least once and
 * in no set order, so a late one must not undo a newer state:
 * - an ended item never runs again (a `running` output notice that lost the
 *   race with the `exited` one);
 * - "Stopping" holds against a late `output`, `events` or `added` notice;
 *   only a `state` notice (a stop given back) runs it again;
 * - `bytes`, the event count and the last line never go back; output that
 *   comes after the end (a `[killed]` read late) still moves them on.
 * A fresh `list` is the only thing that replaces an item outright.
 */
export function mergeNotice(
  current: BackgroundItem | undefined,
  notice: Pick<BackgroundNotice, 'change' | 'item'>,
  /**
   * The notice comes before one already applied to the item (by its `rev`,
   * else the worker's clock): its counts may still move on, its state is
   * past.
   */
  stale = false,
): BackgroundItem {
  const incoming = notice.item
  if (!current) return incoming
  // The counts and the last line go with the most output seen, within one
  // output generation; a newer generation's start over is the truth, even
  // with fewer bytes, and an older one's counts are past.
  const genIn = incoming.outputGen ?? 0
  const genNow = current.outputGen ?? 0
  const ahead =
    genIn > genNow || (genIn === genNow && incoming.bytes > current.bytes)
  const counts = (base: BackgroundItem): BackgroundItem => {
    const merged: BackgroundItem = {
      ...base,
      bytes:
        genIn === genNow
          ? Math.max(incoming.bytes, current.bytes)
          : ahead
            ? incoming.bytes
            : current.bytes,
    }
    const outputGen = ahead ? incoming.outputGen : current.outputGen
    if (outputGen === undefined) delete merged.outputGen
    else merged.outputGen = outputGen
    if (incoming.eventCount !== undefined || current.eventCount !== undefined)
      merged.eventCount = Math.max(
        incoming.eventCount ?? 0,
        current.eventCount ?? 0,
      )
    const lastLine =
      genIn !== genNow
        ? ahead
          ? incoming.lastLine
          : current.lastLine
        : ahead
          ? (incoming.lastLine ?? current.lastLine)
          : (current.lastLine ?? incoming.lastLine)
    if (lastLine === undefined) delete merged.lastLine
    else merged.lastLine = lastLine
    return merged
  }
  if (stale) return counts(current)
  if (isEnded(current)) {
    // The ending stands against a live notice; a `state` notice may still
    // correct how it ended.
    if (isLive(incoming) || notice.change !== 'state') return counts(current)
    return counts(incoming)
  }
  if (
    current.state === 'stopping' &&
    incoming.state === 'running' &&
    notice.change !== 'state'
  ) {
    return counts({
      ...incoming,
      state: 'stopping',
      ...(current.stopRequestedAtMs !== undefined
        ? { stopRequestedAtMs: current.stopRequestedAtMs }
        : {}),
    })
  }
  return counts(incoming)
}

/**
 * A fresh `list` over what this tab already holds: the listed version wins,
 * except for an id a notice updated after the list was asked for, and an
 * item the list no longer has (it left `list`'s window) stays as it was.
 */
export function mergeListed(
  current: readonly BackgroundItem[],
  listed: readonly BackgroundItem[],
  noticedSince: ReadonlySet<string>,
): BackgroundItem[] {
  let next = current.slice()
  for (const item of listed) {
    if (noticedSince.has(item.id) && next.some((i) => i.id === item.id))
      continue
    next = upsertItem(next, item)
  }
  return next.sort((a, b) => a.startedAtMs - b.startedAtMs || a.n - b.n)
}

/**
 * A monitor's events with `incoming` merged in, in `seq` order, each once,
 * the last `MONITOR_EVENTS_KEPT`. A gap's read can land after the newer
 * notice it was asked for, so this is a merge, not an append.
 */
export function appendEvents(
  events: readonly MonitorEvent[],
  incoming: readonly MonitorEvent[],
): MonitorEvent[] {
  const known = new Set(events.map((event) => event.seq))
  const fresh = incoming.filter((event) => !known.has(event.seq))
  if (fresh.length === 0) return events as MonitorEvent[]
  const last = events.length > 0 ? events[events.length - 1].seq : 0
  const merged = fresh.every((event) => event.seq > last)
    ? [...events, ...fresh]
    : [...events, ...fresh].sort((a, b) => a.seq - b.seq)
  return merged.length > MONITOR_EVENTS_KEPT
    ? merged.slice(merged.length - MONITOR_EVENTS_KEPT)
    : merged
}

/** An event's time of day, in the reader's clock: `21:04:12`. */
export function formatEventTime(atMs: number): string {
  if (getDateTimeFormat().clock !== 'system')
    return formatDateTime(atMs, { date: false })
  const d = new Date(atMs)
  const two = (n: number) => String(n).padStart(2, '0')
  return `${two(d.getHours())}:${two(d.getMinutes())}:${two(d.getSeconds())}`
}

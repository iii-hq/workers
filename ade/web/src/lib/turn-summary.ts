import { formatDateTime } from '@iii-dev/console-ui/format'
import { turnStartedAt } from '@/lib/turn-starts'
import type { Message } from '@/types/chat'

/**
 * What the transcript says about a turn: how long it took, when its reply
 * landed, and who answered when that changes.
 */

/**
 * The harness turn a transcript reply belongs to: its entry is
 * `e_<turn_id>_<step>_assistant` (harness/src/ids.rs), a block of it
 * `…:<index>`. Null for a reply streamed here (local ids).
 */
export function harnessTurnOf(messageId: string): string | null {
  return /^e_(.+)_\d+_assistant(?::\d+)?$/.exec(messageId)?.[1] ?? null
}

export interface TurnTimes {
  /**
   * By the id of a turn's first call: how long the turn took. `null` while it
   * runs, and when its start or its end is not known.
   */
  worked: ReadonlyMap<string, number | null>
  /** The newest turn, for `ended` once the chat is idle. */
  lastTurn: string | null
}

/**
 * How long each turn took, from what started it to its closing reply. A turn
 * is told apart by its harness id, so a message sent while it runs (a steer,
 * a nudge, an observer's report) does not split it. A turn a message started
 * runs from that message. One that started without one (`harness::retry`
 * re-runs a failed turn) runs from the start this tab noted when it asked
 * for it, or has no time: never one measured from the failed turn's message.
 * None either when the turn did not close on a reply (stopped in its calls:
 * the transcript does not say when), when what started it is not loaded, and
 * when no time passed (a copied history) or the clock ran backwards.
 *
 * Every turn but the last is over. The last is when the chat is `idle`, or
 * was since (`ended`): a message just sent does not reopen it.
 */
export function turnTimes(
  messages: readonly Message[],
  idle: boolean,
  ended: ReadonlySet<string> = new Set(),
  startedAt: (turnId: string) => number | undefined = turnStartedAt,
): TurnTimes {
  interface Turn {
    key: string
    start: number | null
    end: number | null
    firstCall?: string
  }
  const turns: Turn[] = []
  let turn: Turn | undefined
  // The message no turn has answered yet.
  let asked: Message | null = null
  for (const m of messages) {
    if (m.role === 'user') {
      // A `/compact` sent while the turn ran starts nothing.
      if (!m.command) asked = m
      continue
    }
    if (m.role === 'system') {
      if (m.kind === 'turn-failure') asked = null
      continue
    }
    const key: string = harnessTurnOf(m.id) ?? asked?.id ?? turn?.key ?? ''
    if (turn?.key !== key) {
      turn = {
        key,
        start: startedAt(key) ?? asked?.createdAt ?? null,
        end: null,
      }
      turns.push(turn)
    }
    asked = null
    if (m.role === 'assistant') turn.end = m.createdAt
    if (m.role === 'function-call') {
      turn.end = null
      turn.firstCall ??= m.id
    }
  }
  const worked = new Map<string, number | null>()
  for (const { key, start, end, firstCall } of turns) {
    if (firstCall === undefined) continue
    const over = key !== turn?.key || idle || ended.has(key)
    const ms = over && start !== null && end !== null ? end - start : 0
    worked.set(firstCall, ms > 0 ? ms : null)
  }
  return { worked, lastTurn: turn?.key ?? null }
}

/** `1.2s`, `48s`, `23m 37s`, `1h 05m`. */
export function formatTurnDuration(ms: number): string {
  if (ms < 1000) return `${Math.max(1, Math.round(ms / 100)) / 10}s`
  const seconds = Math.round(ms / 1000)
  if (seconds < 60) return `${seconds}s`
  const minutes = Math.floor(seconds / 60)
  if (minutes < 60)
    return `${minutes}m ${String(seconds % 60).padStart(2, '0')}s`
  const hours = Math.floor(minutes / 60)
  return `${hours}h ${String(minutes % 60).padStart(2, '0')}m`
}

/**
 * `6:45 PM` today; `Oct 27, 6:45 PM` on another day. In the machine's own
 * time zone. System keeps 12-hour with AM/PM: a browser whose language writes
 * 24-hour times (en-GB) showed 5 AM as a bare `5:00`.
 */
export function formatReplyClock(ts: number, now = Date.now()): string {
  const date = new Date(ts)
  const time = formatDateTime(date, {
    locale: 'en-US',
    date: false,
    time: {
      hour: 'numeric',
      minute: '2-digit',
      hour12: true,
    },
  })
  const today = new Date(now)
  const sameDay =
    date.getFullYear() === today.getFullYear() &&
    date.getMonth() === today.getMonth() &&
    date.getDate() === today.getDate()
  if (sameDay) return time
  const day = formatDateTime(date, {
    locale: 'en-US',
    time: false,
    date: {
      month: 'short',
      day: 'numeric',
    },
  })
  return `${day}, ${time}`
}

/**
 * The assistant replies that open with the agent / model header: those whose
 * agent or model differs from the reply before them. The first reply has
 * none (the composer already says who answers), and a reply that names no
 * model is no change of model.
 */
export function assistantHeaderIds(
  messages: readonly Message[],
  agentName?: string,
): Set<string> {
  const ids = new Set<string>()
  let last = null as { agent: string; model?: string } | null
  for (const message of messages) {
    if (message.role !== 'assistant') continue
    const agent = message.agent || agentName || ''
    const model = message.model || last?.model
    if (
      last &&
      (agent !== last.agent || (last.model && model !== last.model))
    ) {
      ids.add(message.id)
    }
    last = { agent, model }
  }
  return ids
}

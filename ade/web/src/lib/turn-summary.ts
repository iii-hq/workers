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

/**
 * A notice that was sent to the agent, and not only written down: what woke
 * Claude Code when its background work ended (`e_idem_cc_wake_…`). It starts a
 * turn as a message does. `harness::send` names its message by the sender's
 * key, the queue, or not at all, and a fork does so with every copy.
 */
export function isSentNotice(message: Message): boolean {
  return (
    message.role === 'system' &&
    message.kind === 'notice' &&
    /^e_(?:idem_|q_|[0-9a-f]{32}$)/.test(message.id)
  )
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
 * runs from that message, or from the end of the turn before it when the
 * message waited for that. One that started without one (`harness::retry`
 * re-runs a failed turn) runs from the start this tab noted when it asked
 * for it, or has no time: never one measured from the failed turn's message.
 *
 * No time is better than a wrong one, so there is none either when the turn
 * did not close on a reply (stopped in its calls: the transcript does not say
 * when), when no time passed (a copied history) or the clock ran backwards,
 * for rows that name no turn (a fork gives its copies new ids), and for the
 * first turn on the page while older messages are not loaded (`partial`):
 * the message above it may be one sent while it ran.
 *
 * A sub-agent the `claude-code` worker runs has entries named `cc-<uuid>`.
 * Each of its turns opens with its prompt (claude-code/src/session-writer.ts),
 * so that message stands for the turn. A notice that woke the agent does too.
 *
 * Every turn but the last is over. The last is when the chat is `idle`, or
 * was since (`ended`): a message just sent does not reopen it.
 */
export function turnTimes(
  messages: readonly Message[],
  {
    idle,
    partial = false,
    ended,
    startedAt = turnStartedAt,
  }: {
    idle: boolean
    partial?: boolean
    ended?: ReadonlySet<string>
    startedAt?: (turnId: string) => number | undefined
  },
): TurnTimes {
  interface Turn {
    id: string | null
    start: number | null
    end: number | null
    firstCall?: string
  }
  const turns: Turn[] = []
  let turn: Turn | undefined
  // When the message no turn has answered yet was sent.
  let asked: number | null = null
  let prompt: string | null = null
  let lastRowAt = 0
  for (const m of messages) {
    if (m.role === 'user' || isSentNotice(m)) {
      // A `/compact` sent while the turn ran starts nothing, and neither does
      // a notice while a message still waits for its answer.
      if (m.role === 'user' ? !m.command : asked === null) {
        asked = m.createdAt
        prompt = m.id
      }
      continue
    }
    if (m.role === 'system') {
      if (m.kind === 'turn-failure') asked = null
      continue
    }
    const named = harnessTurnOf(m.id)
    const id = named ?? (m.id.startsWith('cc-') ? prompt : null)
    if (id === null && turn?.id) {
      // A row this tab made (a sub-agent's approval) among a turn's own: it
      // starts none, and a call still leaves the open turn unclosed.
      if (asked === null && m.role === 'function-call') turn.end = null
      continue
    }
    if (!turn || turn.id !== id) {
      const known = named === null || !(partial && turns.length === 0)
      turn = {
        id,
        start:
          (id === null ? undefined : startedAt(id)) ??
          (known && asked !== null ? Math.max(asked, lastRowAt) : null),
        end: null,
      }
      turns.push(turn)
    }
    asked = null
    lastRowAt = m.createdAt
    if (m.role === 'assistant') turn.end = m.createdAt
    if (m.role === 'function-call') {
      turn.end = null
      turn.firstCall ??= m.id
    }
  }
  const worked = new Map<string, number | null>()
  for (const { id, start, end, firstCall } of turns) {
    if (id === null || firstCall === undefined) continue
    const over = id !== turn?.id || idle || ended?.has(id) === true
    const ms = over && start !== null && end !== null ? end - start : 0
    worked.set(firstCall, ms > 0 ? ms : null)
  }
  return { worked, lastTurn: turn?.id ?? null }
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
 * The model a reply names. acp-client stores the agent's id as the model when
 * the agent reported none, so that one is no model.
 */
export function replyModelId(message: {
  agent?: string
  model?: string
}): string | undefined {
  const model = message.model?.trim()
  return model && model !== message.agent ? model : undefined
}

/**
 * The assistant replies that open with the agent / model header: those whose
 * agent or model differs from the reply before them, and the first one when
 * nothing else on screen says who wrote it (`nameFirst`). A reply that names
 * no model is no change of model.
 */
export function assistantHeaderIds(
  messages: readonly Message[],
  agentName?: string,
  nameFirst = false,
): Set<string> {
  const ids = new Set<string>()
  let last = null as { agent: string; model?: string } | null
  for (const message of messages) {
    if (message.role !== 'assistant') continue
    const agent = message.agent || agentName || ''
    const same = agent === last?.agent
    const model = replyModelId(message) ?? (same ? last?.model : undefined)
    if (last ? !same || (last.model && model !== last.model) : nameFirst) {
      ids.add(message.id)
    }
    last = { agent, model }
  }
  return ids
}

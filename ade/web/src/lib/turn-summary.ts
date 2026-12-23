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

/** A row that ends a turn other than `turn`: its failure, or one of its replies. */
function otherTurnRow(m: Message, turn: string): boolean {
  if (m.role === 'system' && m.kind === 'turn-failure') {
    return !m.id.startsWith(`e_${turn}_`)
  }
  if (m.role !== 'assistant') return false
  const own = harnessTurnOf(m.id)
  return own !== null && own !== turn
}

/**
 * How long the turn took up to this reply: from the turn's own start to the
 * reply's timestamp. A turn a user message started runs from that message.
 * A turn that started without one (`harness::retry` re-runs a failed turn:
 * the failure sits between the message and this reply) runs from the start
 * this tab noted when it asked for it, or has no duration: never one
 * measured from the failed turn's message. Null too when no user message
 * precedes it (a seeded or imported transcript) or no time passed (a copied
 * history stamps a reply with its message's own time) or the clock ran
 * backwards.
 */
export function turnDurationMs(
  messages: readonly Message[],
  assistantId: string,
  startedAt: (turnId: string) => number | undefined = turnStartedAt,
): number | null {
  const index = messages.findIndex((m) => m.id === assistantId)
  if (index < 0) return null
  const reply = messages[index]
  const since = (start: number) => {
    const delta = reply.createdAt - start
    return delta > 0 ? delta : null
  }
  const turn = harnessTurnOf(reply.id)
  const noted = turn ? startedAt(turn) : undefined
  if (noted !== undefined) return since(noted)
  for (let i = index - 1; i >= 0; i--) {
    const m = messages[i]
    // A `/compact` sent while the turn ran starts nothing: not its start.
    if (m.role === 'user' && m.command) continue
    if (m.role === 'user') return since(m.createdAt)
    if (turn && otherTurnRow(m, turn)) return null
  }
  return null
}

/** Where one turn's rows end and the next one's begin. */
function turnEdge(m: Message): boolean {
  return m.role === 'user'
    ? !m.command
    : m.role === 'system' && m.kind === 'turn-failure'
}

/**
 * How long the turn behind a batch of calls took, up to its last reply. Only
 * for the turn's first batch, so the time is said once, and only once the
 * turn is over: something follows it, or the chat is `idle`.
 */
export function turnWorkedMs(
  messages: readonly Message[],
  firstCallId: string | undefined,
  idle: boolean,
): number | null {
  const index = messages.findIndex((m) => m.id === firstCallId)
  if (index < 0) return null
  for (let i = index - 1; i >= 0 && !turnEdge(messages[i]); i--) {
    if (messages[i].role === 'function-call') return null
  }
  let reply: string | null = null
  let end = index + 1
  for (; end < messages.length && !turnEdge(messages[end]); end++) {
    if (messages[end].role === 'assistant') reply = messages[end].id
  }
  if (!reply || (end === messages.length && !idle)) return null
  return turnDurationMs(messages, reply)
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

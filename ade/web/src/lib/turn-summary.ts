import { formatDateTime } from '@iii-dev/console-ui/format'
import { turnStartedAt } from '@/lib/turn-starts'
import type {
  AssistantMessage,
  FunctionCallMessage,
  Message,
} from '@/types/chat'

/**
 * What a reply's footer says about the turn behind it: how long it took,
 * when it landed, and which files the agent's calls wrote on the way.
 */

export interface ChangedFile {
  path: string
  name: string
  additions: number
  deletions: number
  kind: 'write' | 'delete'
}

function record(value: unknown): Record<string, unknown> | null {
  return value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null
}

/** A call's arguments, with the iii envelope peeled when one wraps them. */
function callInput(call: FunctionCallMessage): Record<string, unknown> | null {
  const raw = record(call.input)
  if (!raw) return null
  const details = record(raw.details)
  if (details && Array.isArray(raw.content)) return details
  return raw
}

function lineCount(text: unknown): number {
  if (typeof text !== 'string' || text.length === 0) return 0
  return text.split('\n').length
}

export function fileName(path: string): string {
  return path.split('/').filter(Boolean).pop() ?? path
}

interface Tally {
  additions: number
  deletions: number
  kind: ChangedFile['kind']
}

/**
 * Files touched by a reply's calls, merged by path, newest-first in order
 * of first appearance. Line counts come from the arguments the agent sent
 * (content inserted, ranges removed), so they are exact for the coder and
 * shell writers and conservative (1/1) for pattern replacements.
 */
export function changedFilesFromCalls(
  calls: readonly FunctionCallMessage[],
): ChangedFile[] {
  const byPath = new Map<string, Tally>()
  const bump = (
    path: unknown,
    additions: number,
    deletions: number,
    kind: ChangedFile['kind'] = 'write',
  ) => {
    if (typeof path !== 'string' || !path.trim()) return
    const current = byPath.get(path) ?? { additions: 0, deletions: 0, kind }
    current.additions += additions
    current.deletions += deletions
    if (kind === 'delete') current.kind = 'delete'
    byPath.set(path, current)
  }

  for (const call of calls) {
    if (call.pendingApproval) continue
    const input = callInput(call)
    if (!input) continue
    switch (call.functionId) {
      case 'coder::create-file': {
        const files = Array.isArray(input.files) ? input.files : []
        for (const file of files) {
          const spec = record(file)
          if (spec) bump(spec.path, lineCount(spec.content), 0)
        }
        break
      }
      case 'coder::update-file': {
        const files = Array.isArray(input.files) ? input.files : []
        for (const file of files) {
          const spec = record(file)
          if (!spec) continue
          let additions = 0
          let deletions = 0
          const ops = Array.isArray(spec.ops) ? spec.ops : []
          for (const raw of ops) {
            const op = record(raw)
            if (!op) continue
            const span =
              typeof op.from_line === 'number' && typeof op.to_line === 'number'
                ? Math.max(0, op.to_line - op.from_line + 1)
                : 0
            switch (op.op) {
              case 'insert':
                additions += lineCount(op.content)
                break
              case 'remove':
                deletions += span
                break
              case 'update_lines':
                additions += lineCount(op.content)
                deletions += span
                break
              default:
                additions += 1
                deletions += 1
            }
          }
          bump(spec.path, additions, deletions)
        }
        break
      }
      case 'coder::delete-file': {
        const paths = Array.isArray(input.paths) ? input.paths : []
        for (const path of paths) bump(path, 0, 0, 'delete')
        break
      }
      case 'shell::fs::write':
        bump(input.path, lineCount(input.content), 0)
        break
      case 'shell::fs::sed':
        bump(input.path, 1, 1)
        break
      case 'shell::fs::rm': {
        const paths = Array.isArray(input.paths)
          ? input.paths
          : typeof input.path === 'string'
            ? [input.path]
            : []
        for (const path of paths) bump(path, 0, 0, 'delete')
        break
      }
      default:
        break
    }
  }

  return [...byPath.entries()].map(([path, tally]) => ({
    path,
    name: fileName(path),
    ...tally,
  }))
}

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
  // From the end, where the rows on screen mostly are: each of them asks again
  // on every word of a reply.
  let index = messages.length - 1
  while (index >= 0 && messages[index].id !== assistantId) index--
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
 * The assistant replies that open with the agent / model header: the chat's
 * first reply, and any later reply whose agent or model differs from the
 * reply before it. A model switched mid-chat names itself on its first
 * reply; otherwise the header is not repeated on every turn.
 */
export function assistantHeaderIds(
  messages: readonly Message[],
  agentName?: string,
): Set<string> {
  const ids = new Set<string>()
  // The header (mark, agent, model) names who answers once: on the chat's
  // first reply, and again only when the agent or the model changes. A turn
  // the person starts no longer repeats it on every reply.
  let author: string | null = null
  for (const message of messages) {
    if (message.role !== 'assistant') continue
    const next = `${message.agent || agentName || ''}\u0000${message.model ?? ''}`
    if (next !== author) ids.add(message.id)
    author = next
  }
  return ids
}

/** What set off an agent that is at rest and was written down for it: by the
 *  sender's key, the queue, or without a name (`e_idem_…`, `e_q_…`). */
const isSentNotice = (m: Message) =>
  m.role === 'system' &&
  m.kind === 'notice' &&
  /^e_(?:idem_|q_|[0-9a-f]{32}$)/.test(m.id)

/** A message that begins something new, or lands in what is running. */
const mayStartTurn = (m: Message) =>
  (m.role === 'user' && !m.command && !m.validation) || isSentNotice(m)

const isTurnEnd = (m: Message) =>
  m.role === 'system' &&
  (m.kind === 'turn-failure' || m.id.endsWith('_stopped'))

const saysSomething = (m: Message): m is AssistantMessage =>
  m.role === 'assistant' &&
  (m.content.trim() !== '' || Boolean(m.pictures?.length))

/**
 * The last reply of every turn, with all the calls of its turn: only there
 * stands the line with the time, the copy and the changed files (as in T3
 * Code). Replies and calls of iii's own harness name their turn; for others a
 * message begins one. The turn the agent is at has no line yet.
 */
export function lastReplies(
  messages: readonly Message[],
  working: boolean,
): Map<string, FunctionCallMessage[]> {
  const found = new Map<string, FunctionCallMessage[]>()
  let turn: string | null = null
  let last: AssistantMessage | null = null
  let calls: FunctionCallMessage[] = []
  // Of a turn that has no name, since a message that may have begun it.
  let fresh: FunctionCallMessage[] | null = null
  // What came after the last reply: work of its turn, or something else.
  let goesOn = false
  let isBehind = false
  const close = () => {
    if (last) found.set(last.id, calls)
    last = null
    calls = []
    goesOn = isBehind = false
  }
  for (const message of messages) {
    if (message.role === 'function-call' || saysSomething(message)) {
      const name = harnessTurnOf(message.id)
      const isNew = name && turn ? name !== turn : fresh !== null
      if (message.role === 'function-call') {
        if (name) {
          if (isNew) close()
          else if (fresh) calls.push(...fresh)
          fresh = null
        }
        ;(fresh ?? calls).push(message)
        if (!fresh) {
          goesOn = true
          isBehind = false
        }
      } else {
        const own = fresh
        if (isNew) close()
        if (own) calls.push(...own)
        fresh = null
        last = message
        goesOn = isBehind = false
      }
      if (name || !fresh) turn = name
      continue
    }
    if (mayStartTurn(message)) fresh ??= []
    else if (isTurnEnd(message)) {
      // It is over, whatever comes next. Of one without a word nothing stays.
      close()
      if (fresh) fresh = []
    }
    // A reply sent back for its form is no end: the turn goes on.
    const isNudge = message.role === 'user' && message.validation
    if (!isNudge && (message.role === 'user' || message.role === 'system'))
      isBehind = true
  }
  const reply = last as AssistantMessage | null
  const isDone = isBehind && !goesOn && reply?.stopReason !== 'function_call'
  if (reply && (!working || isDone)) found.set(reply.id, calls)
  return found
}

import type { Conversation } from '../types/chat'
import type { PanelOpenRequest } from '../types/injectable-ui'

type Metadata = Conversation['sessionMetadata']

const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

/** Whether a saved schedule made this chat: cron marks each one with its id. */
export function isScheduleChat(metadata: Metadata): boolean {
  return text(metadata?.cron_schedule) !== undefined
}

/** A chat whose agent started another one, with the title it had then. */
export interface StartedByChat {
  sessionId: string
  title?: string
}

export function startedByChat(metadata: Metadata): StartedByChat | undefined {
  const raw = metadata?.started_by
  if (typeof raw !== 'object' || raw === null) return undefined
  const { kind, session_id, name } = raw as Record<string, unknown>
  const sessionId = kind === 'session' ? text(session_id) : undefined
  return sessionId ? { sessionId, title: text(name) } : undefined
}

/**
 * Who started a chat that no person did, as one line, from the
 * `started_by: { kind, worker, name? }` the harness records when a worker's
 * send makes the chat. A kind this version doesn't know reads as its worker.
 * A chat has its name and link from `startedByChat`.
 */
export function startedByLine(metadata: Metadata): string | undefined {
  const raw = metadata?.started_by
  if (typeof raw !== 'object' || raw === null) return undefined
  const { kind, worker, name } = raw as Record<string, unknown>
  const named = text(name)
  if (kind === 'schedule' || kind === 'workflow')
    return `Started by ${named ? `the ${kind} “${named}”` : `a ${kind}`}`
  if (kind === 'session') return 'Started by another chat'
  const by = text(worker)
  return by && `Started by ${by}${named ? `: ${named}` : ''}`
}

/** `startedByLine` in a word or two: "From Morning check", "From a schedule". */
export function startedByLabel(metadata: Metadata): string | undefined {
  const raw = metadata?.started_by
  if (!startedByLine(metadata)) return undefined
  const { kind, worker, name } = raw as Record<string, unknown>
  if (kind === 'session') return 'From another chat'
  const known = kind === 'schedule' || kind === 'workflow'
  return `From ${text(name) ?? (known ? `a ${kind}` : text(worker))}`
}

/**
 * What opens the schedule that started a chat, on the schedules page: its own
 * row when the record has an id, else the saved schedules. Goes by `kind`, not
 * by worker. Undefined for a chat no schedule started; whether the page is
 * there (`useExtPages`) is the caller's to ask.
 */
export function schedulePanelRequest(
  metadata: Metadata,
): PanelOpenRequest | undefined {
  const raw = metadata?.started_by
  if (typeof raw !== 'object' || raw === null) return undefined
  const { kind, id } = raw as Record<string, unknown>
  if (kind !== 'schedule') return undefined
  const saved = text(id)
  return {
    pageId: 'cron',
    context: { action: 'saved', ...(saved ? { id: saved } : {}) },
  }
}

import type { Conversation } from '../types/chat'

type Metadata = Conversation['sessionMetadata']

const text = (value: unknown): string | undefined =>
  typeof value === 'string' && value.trim() ? value.trim() : undefined

/** Whether a saved schedule made this chat: cron marks each one with its id. */
export function isScheduleChat(metadata: Metadata): boolean {
  return text(metadata?.cron_schedule) !== undefined
}

/**
 * Who started a chat that no person did, as one line, from the
 * `started_by: { kind, worker, name? }` the harness records when a worker's
 * send makes the chat. A kind this version doesn't know reads as its worker.
 */
export function startedByLine(metadata: Metadata): string | undefined {
  const raw = metadata?.started_by
  if (typeof raw !== 'object' || raw === null) return undefined
  const { kind, worker, name } = raw as Record<string, unknown>
  const named = text(name)
  if (kind === 'schedule' || kind === 'workflow')
    return `Started by ${named ? `the ${kind} “${named}”` : `a ${kind}`}`
  const by = text(worker)
  return by && `Started by ${by}${named ? `: ${named}` : ''}`
}

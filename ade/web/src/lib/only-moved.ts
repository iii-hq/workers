import type { MetaUpdatedEvent } from '@/lib/sessions/types'
import type { Conversation } from '@/types/chat'
import { conversationHarnessId } from './harnesses'

type Metadata = Readonly<Record<string, unknown>>

/** A chat's metadata as text: where the person put it and what of it they
 *  read, and all the rest. */
function parts({
  settled,
  snoozed,
  chat_group,
  pinned,
  read_at,
  ...rest
}: Metadata) {
  return {
    place: JSON.stringify([settled, snoozed, chat_group, pinned, read_at]),
    rest: JSON.stringify(rest),
  }
}

/**
 * Whether the event only says that the chat was settled, reopened, snoozed,
 * woken, pinned, unpinned, put into another group or read. That leaves the
 * session's `updated_at` alone, so there is no time to read back.
 */
export function onlyMoved(
  held: Conversation,
  event: Pick<
    MetaUpdatedEvent,
    'title' | 'description' | 'metadata' | 'harness'
  >,
): boolean {
  if (
    event.title !== held.title ||
    (event.description || undefined) !== held.description ||
    (event.harness !== undefined &&
      event.harness !== conversationHarnessId(held))
  )
    return false
  const before = parts(held.sessionMetadata ?? {})
  const after = parts(event.metadata ?? {})
  return before.place !== after.place && before.rest === after.rest
}

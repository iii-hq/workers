import type { ArchiveHold } from '@/lib/archive-hold'
import { errText } from '@/lib/errors'
import { tellListFailure } from '@/lib/list-failure'
import type { Conversation } from '@/types/chat'

type Named = Pick<Conversation, 'id' | 'title'>

/**
 * The pinned ones from the last to the first. Each undo puts a pin back at the
 * place it had, and undoing starts with what was done last.
 */
export function fromTheLastPin<T extends { id: string }>(
  chats: readonly T[],
  pinned: ReadonlySet<string>,
): T[] {
  const place = new Map([...pinned].map((id, at) => [id, at]))
  return [...chats].sort(
    (a, b) => (place.get(b.id) ?? -1) - (place.get(a.id) ?? -1),
  )
}

/**
 * Archive chats together. One that works or asks stays, and so does one the
 * engine refuses; they are named in one line.
 */
export function archiveSeveral(
  chats: readonly Named[],
  {
    holds,
    pinned,
    archivedIds,
    archive,
    allowed,
  }: {
    holds: ReadonlyMap<string, ArchiveHold>
    /** In the order of the pins. */
    pinned: ReadonlySet<string>
    archivedIds: ReadonlySet<string>
    archive: (id: string, refused: (error: unknown) => void) => void
    /** Those that wait for the person, who said yes to archiving them. */
    allowed?: ReadonlySet<string>
  },
): void {
  const stay = new Map<string, string>()
  const tell = ({ id, title }: Named, why: string) => {
    stay.set(id, `“${title}” ${why}`)
    tellListFailure(`Not archived: ${[...stay.values()].join(', ')}`)
  }
  const holdOf = ({ id }: Named) => {
    const hold = holds.get(id)
    return hold === 'asks' && allowed?.has(id) ? undefined : hold
  }
  for (const chat of fromTheLastPin(chats, pinned))
    if (!archivedIds.has(chat.id) && !holdOf(chat))
      archive(chat.id, (error) => tell(chat, `(${errText(error)})`))
  for (const chat of chats) {
    const hold = holdOf(chat)
    if (hold) tell(chat, hold === 'work' ? 'still works' : 'waits for you')
  }
}

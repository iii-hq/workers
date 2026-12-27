import type { Conversation, Message } from '@/types/chat'

/**
 * A chat's folder was gone, and iii put the chat into `dir`. A pick settles
 * that, or a message that goes on there. Without any folder only a pick does.
 */
export interface LostFolder {
  dir: string | null
  message: string
  /** When it was found gone. */
  at: number
  /** The message that found it. It went there unknowingly. */
  foundBy?: string
}

/** In the session's metadata, so that every device asks until it is answered. */
const KEY = 'lost_folder'

/** With the chat's own id: a fork takes the metadata along, and lost nothing. */
export function lostFolderOf(
  conversation: Pick<Conversation, 'id' | 'sessionMetadata'>,
): LostFolder | null {
  const raw = conversation.sessionMetadata?.[KEY]
  if (typeof raw !== 'object' || raw === null) return null
  const { chat, ...lost } = raw as Partial<LostFolder> & { chat?: unknown }
  const known =
    chat === conversation.id &&
    (typeof lost.dir === 'string' || lost.dir === null) &&
    typeof lost.message === 'string' &&
    typeof lost.at === 'number'
  return known ? (lost as LostFolder) : null
}

export function lostFolderPatch(
  chat: string,
  lost: LostFolder | null,
): Record<string, unknown> {
  return { [KEY]: lost ? { ...lost, chat } : undefined }
}

/** What a person wrote: not a command, nor what iii put in. */
const isWritten = (message: Message) =>
  message.role === 'user' &&
  !message.command &&
  !message.notification &&
  !message.reaction &&
  !message.spawn &&
  !message.validation

/** The latest message a person wrote, and what came after it. */
function sinceWritten(messages: readonly Message[]): readonly Message[] {
  for (let at = messages.length - 1; at >= 0; at -= 1)
    if (isWritten(messages[at])) return messages.slice(at)
  return []
}

/**
 * Whether somebody went on in the folder the chat was put into. By what stands
 * in the chat, so it holds for a message from another device, and not for one
 * that was refused or taken back. By its time: which messages are loaded when
 * the folder is found gone, and which later, says nothing.
 */
export function isSettled(
  lost: LostFolder,
  messages: readonly Message[],
): boolean {
  if (lost.dir === null) return false
  const latest = sinceWritten(messages).at(0)
  return (
    latest !== undefined &&
    latest.id !== lost.foundBy &&
    latest.createdAt > lost.at
  )
}

/** Settled for good: that message was answered, so it can't be refused any more. */
export function isAnswered(
  lost: LostFolder,
  messages: readonly Message[],
): boolean {
  return (
    isSettled(lost, messages) &&
    sinceWritten(messages).some(
      ({ role }) => role !== 'user' && role !== 'system',
    )
  )
}

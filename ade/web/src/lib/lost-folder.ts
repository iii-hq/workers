import type { Message } from '@/types/chat'

/** What is wrong with a chat's folder, for as long as the chat is in `dir`. */
export interface FolderProblem {
  dir: string | null
  message: string
  /**
   * The old folder is gone and iii put the chat into `dir`. A pick settles
   * that, or a message that goes on there. Without any folder only a pick does.
   */
  moved?: boolean
  /** With `moved`: when that was found. */
  at?: number
  /** With `moved`: the message that found it. It went there unknowingly. */
  foundBy?: string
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
  problem: FolderProblem,
  messages: readonly Message[],
): boolean {
  if (!problem.moved || problem.dir === null) return false
  const latest = sinceWritten(messages).at(0)
  return (
    latest !== undefined &&
    latest.id !== problem.foundBy &&
    latest.createdAt > (problem.at ?? Number.POSITIVE_INFINITY)
  )
}

/** Settled for good: that message was answered, so it can't be refused any more. */
export function isAnswered(
  problem: FolderProblem,
  messages: readonly Message[],
): boolean {
  return (
    isSettled(problem, messages) &&
    sinceWritten(messages).some(
      ({ role }) => role !== 'user' && role !== 'system',
    )
  )
}

const KEY = 'iii-lost-folders'
/** Chats nobody went back to: the oldest go first. */
const KEPT = 50

type Stored = Record<string, FolderProblem>

function read(): Stored {
  try {
    return (JSON.parse(localStorage.getItem(KEY) ?? '{}') as Stored) ?? {}
  } catch {
    return {}
  }
}

/** The chat already stands in its new folder, so nothing else would tell. */
export function loadLostFolder(chatId: string): FolderProblem | null {
  return read()[chatId] ?? null
}

export function saveLostFolder(
  chatId: string,
  problem: FolderProblem | null,
): void {
  const { [chatId]: before, ...others } = read()
  if (!problem && !before) return
  const next = problem ? { ...others, [chatId]: problem } : others
  try {
    localStorage.setItem(
      KEY,
      JSON.stringify(Object.fromEntries(Object.entries(next).slice(-KEPT))),
    )
  } catch {
    // Not remembered: it is still said until the chat is left.
  }
}

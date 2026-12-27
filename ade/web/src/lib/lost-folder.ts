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
  /** With `moved`: the latest message when it was found, and the one that found it. */
  seen?: string[]
}

/** The latest message somebody wrote; a command such as `/compact` is none. */
export function latestWritten(
  messages: readonly Message[],
): string | undefined {
  for (let at = messages.length - 1; at >= 0; at -= 1) {
    const message = messages[at]
    if (message.role === 'user' && !message.command) return message.id
  }
  return undefined
}

/**
 * Whether somebody went on in the folder the chat was put into. By what stands
 * in the chat, so it holds for a message from another device, and not for one
 * that was refused or taken back.
 */
export function isSettled(
  problem: FolderProblem,
  messages: readonly Message[],
): boolean {
  if (!problem.moved || problem.dir === null) return false
  const latest = latestWritten(messages)
  return latest !== undefined && !problem.seen?.includes(latest)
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

/** What is wrong with a chat's folder, for as long as the chat is in `dir`. */
export interface FolderProblem {
  dir: string | null
  message: string
  /**
   * The old folder is gone and iii put the chat into `dir`. A pick settles
   * that, or the next message there. Without any folder only a pick does.
   */
  moved?: boolean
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

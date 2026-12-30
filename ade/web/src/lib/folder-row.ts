import type { Conversation } from '@/types/chat'

/**
 * The row above the composer: the chat's folder and its branch. It is there
 * while they are being chosen, so for a new chat, and goes with the first
 * message: from then on the chat has the folder it has, and the Context pane
 * says which. Only a chat started without one can still get one, there.
 */
export function shouldShowFolderRow(input: {
  chat: Pick<
    Conversation,
    'draft' | 'started' | 'messages' | 'parentId' | 'spawnedBy'
  >
  /** An imported history that has had no turn here yet: still a new chat. */
  awaitingSetup: boolean
  /**
   * Not known yet whether the chat has started (it loads, or its first
   * message is on its way). No row then, rather than one that goes again.
   */
  undecided: boolean
  /** The chat's folder can't be reached: the person may pick another. */
  folderProblem: boolean
  /** It is gone: `MissingFolderNotice` asks, and one of the two is enough. */
  folderMissing: boolean
  /** "Keep folder and branch above the message box" (`lib/message-bar.ts`). */
  keep?: boolean
}): boolean {
  const { chat } = input
  if (input.folderMissing) return false
  if (input.folderProblem || input.keep) return true
  // A notice is no message: a refused first message leaves one behind.
  const hasMessages = chat.messages.some((m) => m.role !== 'system')
  if (chat.draft) return !hasMessages
  if (input.undecided) return false
  if (input.awaitingSetup) return true
  // A sub-agent's folder was chosen by whoever started it.
  return !chat.started && !hasMessages && !chat.parentId && !chat.spawnedBy
}

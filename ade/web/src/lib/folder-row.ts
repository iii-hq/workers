import type { Conversation } from '@/types/chat'

/**
 * The row above the composer: the chat's folder and its branch. It is there
 * while they are being chosen, so for a new chat, and goes with the first
 * message: from then on the chat has the folder it has, and the Context pane
 * says which. Nothing else offers the choice.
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
  /** The chat's folder is gone or can't be reached: the person has to pick. */
  folderProblem: boolean
}): boolean {
  const { chat } = input
  if (input.folderProblem) return true
  // A notice is no message: a refused first message leaves one behind.
  const hasMessages = chat.messages.some((m) => m.role !== 'system')
  if (chat.draft) return !hasMessages
  if (input.undecided) return false
  if (input.awaitingSetup) return true
  // A sub-agent's folder was chosen by whoever started it.
  return !chat.started && !hasMessages && !chat.parentId && !chat.spawnedBy
}

/** Why the folder can't be changed right now, or null when it can. */
export function folderLockReason(input: {
  working: boolean
  blocked: boolean
  /** The worker that reads folders is still being looked for. */
  loading?: boolean
}): string | null {
  if (input.working) return "Can't be changed while the agent works."
  if (input.blocked) return "Can't be changed until the harness runs."
  if (input.loading) return 'The folders are still loading.'
  return null
}

import { useSyncExternalStore } from 'react'
import type { Conversation } from '@/types/chat'

/**
 * The row above the composer: the chat's folder and its branch. It is there
 * while they are being chosen, so for a new chat, and goes with the first
 * message. "Keep folder and branch above the composer" keeps it for good.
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
  /** The setting. */
  keep: boolean
}): boolean {
  const { chat } = input
  if (input.keep || input.folderProblem) return true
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

const KEY = 'iii-keep-folder-row'
const CHANGE_EVENT = 'iii:keep-folder-row'

/** Per browser, like the send key. Off by default. */
export function loadKeepFolderRow(): boolean {
  try {
    return localStorage.getItem(KEY) === 'true'
  } catch {
    return false
  }
}

export function saveKeepFolderRow(keep: boolean): void {
  try {
    localStorage.setItem(KEY, String(keep))
  } catch {
    // best-effort persistence
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  // Another tab's change arrives as a storage event; this tab's as ours.
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useKeepFolderRow(): boolean {
  return useSyncExternalStore(subscribe, loadKeepFolderRow, () => false)
}

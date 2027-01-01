/**
 * Outside requests to show one chat: a setup wizard example, a page that
 * started a turn, a `@session` pill. A chat pane on its narrow list page
 * follows them into its chat page; a change of the active chat alone (a
 * deletion moving on to the next chat) does not move it.
 */
type ChatShownListener = (conversationId: string) => void

const listeners = new Set<ChatShownListener>()

export function requestChatShown(conversationId: string): void {
  for (const listener of listeners) listener(conversationId)
}

export function onChatShownRequest(listener: ChatShownListener): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** The latest request waits for a pane when none is mounted yet, so what was
 *  asked for while the chat page is still opening is not lost. */
function heldRequests<T>() {
  const waiting = new Set<(request: T) => void>()
  let pending: { request: T } | null = null
  return {
    request: (request: T): void => {
      if (waiting.size === 0) {
        pending = { request }
        return
      }
      for (const listener of waiting) listener(request)
    },
    on: (listener: (request: T) => void): (() => void) => {
      waiting.add(listener)
      if (pending !== null) {
        const { request } = pending
        pending = null
        listener(request)
      }
      return () => {
        waiting.delete(listener)
      }
    },
  }
}

/**
 * Outside requests for a new chat, dispatched from the app shell: one that
 * asks for its project, one in the project of the chat that is open, or of the
 * one New chat was pressed in while its question was still up, and one without
 * a project.
 */
export type ChatDialog =
  | 'new-chat'
  | 'new-chat-here'
  | 'new-chat-where-asked'
  | 'new-chat-without-project'

const dialogs = heldRequests<ChatDialog>()
export const requestChatDialog = dialogs.request
export const onChatDialogRequest = dialogs.on

/** A chat in a project's folder, once the project was added. */
export interface ProjectChatRequest {
  folder: string
  /** The unsent chat the project was picked for; without it, a new one. */
  chatId?: string
}

const projectChats = heldRequests<ProjectChatRequest>()
export const requestProjectChat = projectChats.request
export const onProjectChatRequest = projectChats.on

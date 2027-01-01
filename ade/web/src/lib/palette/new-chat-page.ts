import { useSyncExternalStore } from 'react'

/**
 * "New chat in…", the palette's page with the projects. A chat pane asks, and
 * keeps the question: it knows the chat, its text and its files. The palette
 * lends it the window, so the question and the search are one window, and the
 * way back leads from one into the other.
 */
export interface NewChatQuestion {
  /** The window was closed over it: Escape, a click beside it, ⌘K. */
  dismiss: () => void
  /** Something else was opened in the window: nothing is answered. */
  leave: () => void
}

let question: NewChatQuestion | null = null
/** Where the page is drawn; null while the palette doesn't show it. */
let slot: HTMLElement | null = null
const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}
const changed = () => {
  for (const listener of [...listeners]) listener()
}

export function openNewChatPage(next: NewChatQuestion): void {
  question = next
  changed()
}

/** The question is answered or withdrawn. `only`: leave another pane's alone. */
export function closeNewChatPage(only: NewChatQuestion): void {
  if (question !== only) return
  question = null
  changed()
}

/** Whether a pane is asking right now. */
export const isAskingForProject = () => question !== null

/** Something else goes into the window; the chat stays as it is. */
export function leaveNewChatPage(): void {
  question?.leave()
}

/** The window closes. True when there was a question in it. */
export function dismissNewChatPage(): boolean {
  if (!question) return false
  question.dismiss()
  return true
}

export function setNewChatPageSlot(element: HTMLElement | null): void {
  slot = element
  changed()
}

export const useNewChatQuestion = () =>
  useSyncExternalStore(
    subscribe,
    () => question,
    () => null,
  )
export const useNewChatPageSlot = () =>
  useSyncExternalStore(
    subscribe,
    () => slot,
    () => null,
  )

/**
 * A chat's own window turns into another one by a reload, which forgets
 * whatever only this page has. So it waits for messages on their way out, for
 * files and for drafts, and stays where it is, with a word, when they don't
 * get there or something here is not saved.
 */

import { useSyncExternalStore } from 'react'
import { chatSendsSettled, chatsSending, heldMessage } from '@/lib/chat-sends'

/** The longest the window waits. A large file can take more: then it stays. */
export const LEAVING_WAIT_MS = 30_000

const UNSAVED_WORK = 'something here is not saved. Save it or discard it first.'
const STILL_SENDING = 'a message is still being sent.'
const STILL_SAVING = 'a file or a draft is still being saved.'

export interface LeavingState {
  /** Waiting for what is still under way. */
  waiting: boolean
  /** Why the window stayed. */
  stayed: string | null
}

let state: LeavingState = { waiting: false, stayed: null }
const listeners = new Set<() => void>()
let saveDrafts: ((chat?: string) => Promise<void>) | null = null
/** Asked for last, and what the window does once nothing is under way. */
let next: (() => void) | null = null
let leaving: Promise<boolean> = Promise.resolve(false)

function set(change: LeavingState): void {
  state = change
  for (const listener of listeners) listener()
}

/** `save` resolves once every draft on this page (or `chat`'s) is with its session. */
export function saveDraftsWith(
  save: (chat?: string) => Promise<void>,
): () => void {
  saveDrafts = save
  return () => {
    if (saveDrafts === save) saveDrafts = null
  }
}

/** Whether the browser would ask before a reload: a "Cancel" there comes too late for the address. */
export function hasUnsavedWork(): boolean {
  return !window.dispatchEvent(new Event('beforeunload', { cancelable: true }))
}

/**
 * Resolves once every message and draft on this page (or only `chat`'s) has
 * arrived; rejects with why not.
 */
export async function nothingUnderWay(chat?: string): Promise<void> {
  const sending = () =>
    chatsSending().filter((id) => chat === undefined || id === chat)
  let doing = STILL_SENDING
  const settled = async () => {
    for (;;) {
      const held = heldMessage(chat)
      if (held) throw new Error(held)
      doing = STILL_SENDING
      for (const id of sending())
        if (!(await chatSendsSettled(id, LEAVING_WAIT_MS)))
          throw new Error(STILL_SENDING)
      // After the messages: one that fails goes back into the draft.
      doing = STILL_SAVING
      await saveDrafts?.(chat)
      if (sending().length === 0) return
    }
  }
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<never>((_resolve, reject) => {
    timer = setTimeout(
      () => reject(new Error(heldMessage(chat) ?? doing)),
      LEAVING_WAIT_MS,
    )
  })
  await Promise.race([settled(), late]).finally(() => clearTimeout(timer))
}

/**
 * Run `go`, which reloads the page, once nothing gets lost by it; `false` if
 * the window stays. Asked again meanwhile, the last one counts.
 */
export function leaveWindow(go: () => void): Promise<boolean> {
  const underWay = next !== null
  next = go
  if (underWay) return leaving
  const work = async () => {
    try {
      if (hasUnsavedWork()) throw new Error(UNSAVED_WORK)
      set({ waiting: true, stayed: null })
      await nothingUnderWay()
      if (hasUnsavedWork()) throw new Error(UNSAVED_WORK)
      set({ waiting: false, stayed: null })
      next?.()
      return true
    } catch (error) {
      const reason = error instanceof Error ? error.message : String(error)
      set({ waiting: false, stayed: `This window stays as it is: ${reason}` })
      return false
    } finally {
      next = null
    }
  }
  leaving = work()
  return leaving
}

export function forgetWhyStayed(): void {
  set({ ...state, stayed: null })
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function useLeavingWindow(): LeavingState {
  const read = () => state
  return useSyncExternalStore(subscribe, read, read)
}

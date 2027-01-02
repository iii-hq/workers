/**
 * A few seconds to take a sidebar action back. What was done is done at once;
 * the offer holds how to undo it, and what to clean up once it stands.
 */
import { useSyncExternalStore } from 'react'
import { insideDialog, isTyping } from '@/hooks/use-keybindings'
import { matchesKeybinding } from '@/lib/keybindings/registry'

export const UNDO_MS = 5_000

export interface UndoOffer {
  /** Actions of one kind in a row are one notice, undone together. */
  kind: string | symbol
  /** What was done, for that many of them: "2 chats archived". */
  summary: (count: number) => string
  undo: () => void
  /** The offer ran out: let go of what was only kept for the undo. */
  commit?: () => void
  /** Done from the keyboard, by a control that is gone now: focus Undo. */
  focus?: boolean
}

export interface UndoNotice {
  text: string
  undo: () => void
  focus: boolean
}

let offers: UndoOffer[] = []
let notice: UndoNotice | null = null
let timer: ReturnType<typeof setTimeout> | undefined
/** What keeps the notice open: either one is enough. */
export type UndoHold = 'pointer' | 'focus'
const holds = new Set<UndoHold>()
/** The undo shortcut is this notice's, also in the composer, until the person
 *  presses another key or edits text: from then on it is the field's own. */
let claimsShortcut = false
const listeners = new Set<() => void>()

/** The latest actions of one kind, the newest last. */
function latestGroup(): UndoOffer[] {
  const kind = offers.at(-1)?.kind
  let from = offers.length
  while (from > 0 && offers[from - 1].kind === kind) from--
  return offers.slice(from)
}

function refresh(focus = false): void {
  const group = latestGroup()
  const last = group.at(-1)
  notice = last
    ? {
        text: last.summary(group.length),
        focus,
        undo: () => {
          if (!group.every((offer) => offers.includes(offer))) return
          offers = offers.filter((offer) => !group.includes(offer))
          // The newest first, so each finds things as it left them.
          for (const offer of [...group].reverse()) offer.undo()
          refresh()
        },
      }
    : null
  if (!notice) {
    clearTimeout(timer)
    holds.clear()
    releaseShortcut()
  }
  for (const listener of listeners) listener()
}

function countDown(): void {
  clearTimeout(timer)
  if (holds.size > 0) return
  timer = setTimeout(() => {
    const expired = offers
    offers = []
    refresh()
    for (const offer of expired) offer.commit?.()
  }, UNDO_MS)
}

const MODIFIERS = new Set(['Meta', 'Control', 'Alt', 'Shift'])

/**
 * Heard before the page: the composer's editor answers the key itself. Any
 * other field, a terminal or a code editor keeps its own, and where nobody is
 * typing the page's shortcut is enough (`shortcutUndo`).
 */
function onKeyDown(event: KeyboardEvent): void {
  if (event.isComposing || MODIFIERS.has(event.key)) return
  if (!matchesKeybinding('chat.undo', event)) {
    releaseShortcut()
    return
  }
  const target = event.target as Element | null
  if (insideDialog(target)) return
  if (!target?.closest?.('.composer-shell')) {
    releaseShortcut()
    return
  }
  event.preventDefault()
  event.stopImmediatePropagation()
  if (!event.repeat) notice?.undo()
}

function claimShortcut(): void {
  if (claimsShortcut || typeof window === 'undefined') return
  claimsShortcut = true
  window.addEventListener('keydown', onKeyDown, true)
  window.addEventListener('beforeinput', releaseShortcut, true)
}

function releaseShortcut(): void {
  if (!claimsShortcut) return
  claimsShortcut = false
  window.removeEventListener('keydown', onKeyDown, true)
  window.removeEventListener('beforeinput', releaseShortcut, true)
}

/** Offer to undo what was just done. Each new offer starts the time again.
 *  What it returns takes the offer back: it wasn't done after all. */
export function offerUndo(offer: UndoOffer): () => void {
  offers = [...offers, offer]
  claimShortcut()
  refresh(offer.focus)
  countDown()
  return () => {
    if (!offers.includes(offer)) return
    offers = offers.filter((other) => other !== offer)
    refresh()
  }
}

/** The pointer or the focus is on the notice: it stays until both are gone. */
export function holdUndo(by: UndoHold, hold: boolean): void {
  if (holds.has(by) === hold || !notice) return
  if (hold) holds.add(by)
  else holds.delete(by)
  countDown()
}

export function currentUndo(): UndoNotice | null {
  return notice
}

/** What the undo shortcut does where it is not claimed: nothing in a field,
 *  whose own undo it is, and nothing behind a dialog. */
export function shortcutUndo(at: Element | null): (() => void) | undefined {
  return isTyping(at) || insideDialog(at) ? undefined : notice?.undo
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

export function useUndoNotice(): UndoNotice | null {
  return useSyncExternalStore(subscribe, currentUndo, () => null)
}

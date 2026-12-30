import { type RefObject, useEffect, useState } from 'react'
import { flushSync } from 'react-dom'
import {
  applyDocumentTheme,
  readThemePreference,
  resolveTheme,
} from '@/hooks/use-theme'

/** The chat somebody clicked or wrote in last, and its pane; for a page beside
 *  a chat the pane alone. */
interface Place {
  chat: Element | null
  pane: Element | null
}

const placeOf = (target: EventTarget | null): Place => {
  const element = target instanceof Element ? target : null
  // A side chat's header stands in the panel's own, above the chat.
  const beside = element?.closest('[data-side-chat-header]')?.closest('aside')
  return {
    chat:
      beside?.querySelector('[data-side-chat-view]') ??
      element?.closest('[data-chat-session-id], [data-side-chat-view]') ??
      null,
    pane: element?.closest('[data-workspace-pane-id]') ?? null,
  }
}

let lastUsed: Place | null = null
/** What is in no pane, the sidebar or a toolbar over the page, is used on the
 *  way: the chat before it stays the one. */
const use = (event: Event) => {
  const place = placeOf(event.target)
  if (place.chat || place.pane) lastUsed = place
}

/** Not in a tab behind another one: that has its size, and isn't seen. */
const isSeen = (element: Element) =>
  element.checkVisibility?.({ checkVisibilityCSS: true }) !== false

const seenIn = (place: ParentNode, selector: string) =>
  Array.from(place.querySelectorAll(selector)).filter(isSeen)

/**
 * The chat a print or a copy of everything is for: the one used last. Null when
 * that was a page beside the chat, or when a dialog is open over it: the browser
 * does as it does.
 */
export function listInUse(): Element | null {
  // On a phone a side chat is in a dialog itself. What only floats beside the
  // chat covers nothing: a popover, the card of the tour.
  const dialog = seenIn(
    document,
    ':is([role="dialog"], [role="alertdialog"]):not([data-slot="popover-content"], [data-quick-edit], [popover], [aria-modal="false"])',
  ).at(-1)
  if (dialog) return seenIn(dialog, '[data-message-list]')[0] ?? null
  const { chat, pane } = lastUsed ?? placeOf(document.activeElement)
  const place =
    [chat, pane].find((one) => one?.isConnected && isSeen(one)) ?? document
  return seenIn(place, '[data-message-list]')[0] ?? null
}

/** Marks the way from the page down to `list`: print.css shows only that. */
function markWay(list: HTMLElement): () => void {
  const way: HTMLElement[] = []
  for (
    let element = list.parentElement;
    element;
    element = element.parentElement
  ) {
    way.push(element)
    element.dataset.printWay = ''
  }
  list.dataset.printList = ''
  // Paper is light.
  applyDocumentTheme('light')
  return () => {
    for (const element of way) delete element.dataset.printWay
    delete list.dataset.printList
    // Read anew: the system can have changed over while the window was open.
    applyDocumentTheme(resolveTheme(readThemePreference()))
  }
}

/**
 * True while this chat is being printed: the list then draws every loaded row
 * and not only those near the view. The browser takes its picture of the page
 * as soon as `beforeprint` returns, so they are drawn before it does.
 */
export function usePrintChat(
  containerRef: RefObject<HTMLElement | null>,
  /** False while the empty chat shows: there is no list then. */
  mounted: boolean,
): boolean {
  const [printing, setPrinting] = useState(false)
  useEffect(() => {
    const options = { capture: true, passive: true }
    // One function for every chat: the page keeps it once.
    window.addEventListener('focusin', use, options)
    window.addEventListener('pointerdown', use, options)
  }, [])
  useEffect(() => {
    const list = containerRef.current
    if (!mounted || !list) return
    let unmark: (() => void) | null = null
    const before = () => {
      if (unmark || listInUse() !== list) return
      flushSync(() => setPrinting(true))
      unmark = markWay(list)
    }
    const after = () => {
      if (!unmark) return
      unmark()
      unmark = null
      setPrinting(false)
    }
    window.addEventListener('beforeprint', before)
    window.addEventListener('afterprint', after)
    return () => {
      window.removeEventListener('beforeprint', before)
      window.removeEventListener('afterprint', after)
      after()
    }
  }, [containerRef, mounted])
  return printing
}

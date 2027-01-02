/**
 * Which sessions the live preview shows, in stacking order (last = front),
 * shared between the overlay (which subscribes) and the surfaces that
 * take a card over (the expand control, which hides it). A tab the user
 * opened themselves never gets a card: its start event carries
 * `preview: false`, so the overlay skips it in every console window.
 *
 * A browser page on screen is the live view: while one is, no card floats
 * beside it, whatever opened the page, and the tab it shows loses its card,
 * as if the card itself had been expanded. A tab that waits for a person is
 * never without a place: the page says so while there is one, and a card
 * comes up as soon as there is none, and goes again with the request.
 */

import type { Host } from '@iii-dev/console-ui'
import { handoffKey, subscribeHandoffs, waitingHandoffs } from '../lib/handoffs'

const NONE: readonly string[] = []

let order: readonly string[] = []
/** The browser pages on screen, each with the tab it shows. */
const pages = new Map<symbol, string | null>()
/** The requests a card came up for: one the person hid stays away. */
const raised = new Set<string>()
/** The tabs with a card only because they wait. */
const guests = new Set<string>()
const listeners = new Set<() => void>()

function notify() {
  for (const listener of [...listeners]) listener()
}

function set(next: readonly string[]) {
  order = next
  notify()
}

/** Every request without a page to show it brings its tab to the front, once;
 * a card that came up only for a request goes when nothing is asked there. */
function followWaiting() {
  const before = order
  const waiting = waitingHandoffs()
  const keys = new Set(waiting.map(handoffKey))
  for (const key of raised) if (!keys.has(key)) raised.delete(key)
  for (const id of guests) {
    if (waiting.some((h) => h.session_id === id)) continue
    guests.delete(id)
    order = order.filter((other) => other !== id)
  }
  if (pages.size === 0) {
    for (const h of waiting) {
      if (raised.has(handoffKey(h))) continue
      raised.add(handoffKey(h))
      if (!order.includes(h.session_id)) guests.add(h.session_id)
      order = [...order.filter((id) => id !== h.session_id), h.session_id]
    }
  }
  if (order !== before) notify()
}
subscribeHandoffs(followWaiting)

export function subscribeBrowserOverlay(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

/** Sessions on the deck, back to front. Empty for no overlay. */
export function browserOverlaySessions(): readonly string[] {
  return pages.size > 0 ? NONE : order
}

/**
 * A browser page is on screen, showing this tab (null for none). Returns
 * what to call when the page goes away or shows another tab.
 */
export function browserPageShows(sessionId: string | null): () => void {
  const page = Symbol('browser page')
  pages.set(page, sessionId)
  if (sessionId) {
    order = order.filter((id) => id !== sessionId)
    // Still waiting when the page goes away: its card comes up again.
    for (const h of waitingHandoffs()) if (h.session_id === sessionId) raised.delete(handoffKey(h))
  }
  notify()
  return () => {
    if (!pages.delete(page)) return
    followWaiting()
    notify()
  }
}

/** A session started: it lands on top, but under the tabs that wait for a
 * person, whose button only the front card shows. */
export function showBrowserOverlay(sessionId: string): void {
  guests.delete(sessionId)
  if (order.includes(sessionId) || [...pages.values()].includes(sessionId)) return
  const waiting = new Set(waitingHandoffs().map((h) => h.session_id))
  const next = [...order]
  let at = next.length
  while (!waiting.has(sessionId) && at > 0 && waiting.has(next[at - 1])) at -= 1
  next.splice(at, 0, sessionId)
  set(next)
}

/** The user picked a card from the deck: it comes to the front. */
export function bringBrowserOverlayToFront(sessionId: string): void {
  if (!order.includes(sessionId) || order[order.length - 1] === sessionId) return
  set([...order.filter((id) => id !== sessionId), sessionId])
}

/** Drop the card for this session (hidden, expanded, or stopped). */
export function hideBrowserOverlay(sessionId: string): void {
  if (order.includes(sessionId)) set(order.filter((id) => id !== sessionId))
}

/**
 * Open the browser page on a session, the one explicit way in: the card
 * for it goes away since the page now shows it.
 */
export function openBrowserPane(host: Host, sessionId: string): void {
  hideBrowserOverlay(sessionId)
  host.panels?.open({ pageId: 'browser', context: { sessionId } })
}

/**
 * The browser page in a workspace tab of its own, showing this session. The
 * tab is the console's (`ade::workspace::open`, `new-tab`); the context
 * goes through the page registry once the tab is up, which is a round trip
 * away, so the page reads the front session meanwhile.
 */
export function openBrowserWindow(host: Host, sessionId: string): void {
  hideBrowserOverlay(sessionId)
  void host.iii
    .call('ade::workspace::open', { screen: 'ext:browser', placement: 'new-tab' })
    .then(() => host.panels?.open({ pageId: 'browser', context: { sessionId } }))
    .catch(() => host.panels?.open({ pageId: 'browser', context: { sessionId } }))
}

/** Test seam. */
export function resetBrowserOverlayStore(): void {
  order = []
  pages.clear()
  raised.clear()
  guests.clear()
}

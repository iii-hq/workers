/**
 * Which devices the live preview shows, in stacking order (last = front),
 * shared between the overlay, the expand control and the page.
 * Keys are `<worker>/<tenant>/<udid>` (`deviceKey`). A card never covers a simulator the page shows
 * live in this window, and a boot started from the page never gets one: its
 * `on-device-changed` event carries `preview: false`.
 */

import type { Host } from '@iii-dev/console-ui'
import { parseDeviceKey } from '../lib/api'

/** A hidden card stays hidden while activity keeps coming at least this often. */
const DISMISS_IDLE_MS = 120_000

let order: readonly string[] = []
const listeners = new Set<() => void>()
/** Keys the page shows live right now (one count per mount). */
const onPage = new Map<string, number>()
/** Keys the user hid, with the last activity seen since. */
const dismissed = new Map<string, number>()

/** The chats whose agent drives each device. One that no agent ever drove has none. */
const drivers = new Map<string, readonly string[]>()

function set(next: readonly string[]) {
  order = next
  for (const listener of [...listeners]) listener()
}

export function subscribeOverlay(listener: () => void): () => void {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function overlayCards(): readonly string[] {
  return order
}

/**
 * Whether a device's card belongs on the screen with `chat` open: an agent of that chat drives it, or
 * a helper the chat started. One that no agent drives (Xcode, a terminal, a script) is nobody's and
 * shows everywhere. Without an open chat, or in a console that doesn't name it, all of them show.
 */
export function belongsTo(key: string, chat: string | null | undefined): boolean {
  const chats = drivers.get(key)
  return !chats || !chat || chats.includes(chat)
}

/** Whose device it is now. What a person or a script does there changes nothing about that. */
export function setDriver(key: string, chats: unknown): void {
  if (!Array.isArray(chats) || chats.length === 0 || !chats.every((id) => typeof id === 'string')) return
  if (drivers.get(key)?.join() === chats.join()) return
  drivers.set(key, chats)
  // A new list, so that whoever shows it looks at the drivers again.
  set([...order])
}

/** The device stopped: the next start is anybody's again. */
export function forgetDriver(key: string): void {
  drivers.delete(key)
}

/**
 * Bring a simulator's card up. Plain agent activity respects a hide until it
 * pauses for DISMISS_IDLE_MS; `force` (a boot, `open`) doesn't.
 */
export function showCard(key: string, force = false): void {
  if (onPage.has(key)) return
  const hiddenAt = dismissed.get(key)
  if (!force && hiddenAt !== undefined && Date.now() - hiddenAt < DISMISS_IDLE_MS) {
    dismissed.set(key, Date.now())
    return
  }
  dismissed.delete(key)
  if (order[order.length - 1] === key) return
  set([...order.filter((k) => k !== key), key])
}

export function bringToFront(key: string): void {
  if (order.includes(key)) showCard(key)
}

export function hideCard(key: string): void {
  if (order.includes(key)) set(order.filter((k) => k !== key))
}

/** The user's hide: agent activity won't bring it straight back. */
export function dismissCard(key: string): void {
  dismissed.set(key, Date.now())
  hideCard(key)
}

/** The page shows this simulator live: no card for it until released. */
export function claimOnPage(key: string): () => void {
  onPage.set(key, (onPage.get(key) ?? 0) + 1)
  hideCard(key)
  return () => {
    const left = (onPage.get(key) ?? 1) - 1
    if (left > 0) onPage.set(key, left)
    else onPage.delete(key)
  }
}

/** Open the page on this device; its card goes away. */
export function openDevicePane(host: Host, pageId: string, key: string): void {
  hideCard(key)
  host.panels?.open({ pageId, context: { ...parseDeviceKey(key) } })
}

/**
 * The browser's side of a chat's own window: finding or opening it by name,
 * its address, and its size. It opens wide enough for a panel beside the
 * chat, or as big as the last one was, and never bigger than the screen.
 */

import { chatWindowFromHash, hashForChatWindow } from '@/hooks/use-hash-route'

const KEY = 'iii-chat-window-size'
const START = { width: 1080, height: 800 }
const SMALLEST = { width: 400, height: 360 }
const SAVE_DELAY_MS = 300

function lastSize(): { width: number; height: number } {
  try {
    const { width, height } = JSON.parse(
      window.localStorage.getItem(KEY) ?? '{}',
    )
    if (Number.isFinite(width) && Number.isFinite(height))
      return { width, height }
  } catch {
    // Blocked or unreadable: as the first time.
  }
  return START
}

/** The features `window.open` takes; they count only for a new window. */
function chatWindowFeatures(from: Pick<Window, 'screen'>): string {
  const last = lastSize()
  const within = (side: 'width' | 'height', room: number) =>
    Math.round(
      Math.min(Math.max(last[side], SMALLEST[side]), room || START[side]),
    )
  const width = within('width', from.screen.availWidth)
  const height = within('height', from.screen.availHeight)
  return `popup=yes,width=${width},height=${height}`
}

/**
 * Remember this window's size for the next one. Only a window of its own has
 * a size to remember: a tab at the chat's address has the browser's.
 */
export function rememberChatWindowSize(): () => void {
  if (window.menubar?.visible !== false) return () => {}
  let timer: number | undefined
  const onResize = () => {
    window.clearTimeout(timer)
    timer = window.setTimeout(() => {
      const size = { width: window.innerWidth, height: window.innerHeight }
      try {
        window.localStorage.setItem(KEY, JSON.stringify(size))
      } catch {
        // best-effort
      }
    }, SAVE_DELAY_MS)
  }
  window.addEventListener('resize', onResize)
  return () => {
    window.clearTimeout(timer)
    window.removeEventListener('resize', onResize)
  }
}

/** The window of that name, or a new blank one; `null` when the browser blocks it. */
export function openNamedWindow(from: Window, name: string): Window | null {
  try {
    return from.open('', name, chatWindowFeatures(from))
  } catch {
    return null
  }
}

/** Whether a window found by its name is already the chat's, not a blank one. */
export function showsChat(popup: Window, id: string): boolean {
  try {
    const { hash } = popup.location
    // With settings open over the chat the name still says whose it is.
    return chatWindowFromHash(hash) === id || hash.startsWith('#/configuration')
  } catch {
    return false
  }
}

export function chatWindowAddress(
  from: Window,
  id: string,
  entryId?: string,
): string {
  const { origin, pathname, search } = from.location
  return `${origin}${pathname}${search}${hashForChatWindow(id, entryId)}`
}

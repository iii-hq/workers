/**
 * What a caller of `host.panels.open` asks of the browser page: a palette
 * row, a preview card, "Open in browser" in a transcript.
 */

import type { ExtensionIii, PanelContextEvent } from '@iii-dev/console-ui'
import { type BrowserSessionStart, startBrowserSession } from '../lib/browser'

export interface PanelRequest {
  /** Show this tab. */
  sessionId?: string
  /** Open a tab, on `url` or blank (`openRequested`). */
  open?: { incognito: boolean; url?: string }
  /** Show this saved set of annotations. */
  savedSet?: string
}

export function panelRequest(context: unknown): PanelRequest {
  if (!context || typeof context !== 'object' || Array.isArray(context)) return {}
  const { type, sessionId, url, key, incognito } = context as Record<string, unknown>
  const request: PanelRequest = {}
  if (typeof sessionId === 'string' && sessionId) request.sessionId = sessionId
  if (type === 'saved-set' && typeof key === 'string') request.savedSet = key
  if (type === 'new-tab') {
    request.open = { incognito: incognito === true }
    if (typeof url === 'string' && url) request.open.url = url
  }
  return request
}

/** The last request a tab was opened for, over all pages. */
interface Opening {
  id: number
  tab: Promise<BrowserSessionStart | null> | null
  /** When it answered, epoch ms. */
  at?: number
  /** The pages that have it. */
  had?: Set<string>
}

/** A page that the request itself put on screen may come after the answer. */
const LATE_MS = 5_000

/** Kept outside this module: an updated worker brings a new copy of it, while
 * the console goes on counting its requests, and both start over together
 * when the console is reloaded. */
const OPENING = Symbol.for('iii.browser-ui.last-opening')
const kept = globalThis as { [OPENING]?: Opening }

/**
 * The tab a panel request opens, for the chat the request came from, else the
 * page's `conversation`. A request opens one tab: every page on screen gets it,
 * and those that ask before the tab is there, or right after, share it. Each
 * (`page`) gets it once. Null when there is nothing to open any more: a console hands the last request again to a page
 * that comes back, and the standalone shell (`fromAddress`) has it in its
 * address and sends it again when that is reloaded.
 */
export function openRequested(
  iii: ExtensionIii,
  event: Pick<PanelContextEvent, 'id' | 'conversationId'>,
  open: NonNullable<PanelRequest['open']>,
  conversation: string | null,
  fromAddress: boolean,
  page = '',
): Promise<BrowserSessionStart | null> | null {
  const last = kept[OPENING]
  if (last && event.id <= last.id) {
    const late = last.at !== undefined && Date.now() - last.at > LATE_MS
    if (event.id < last.id || late || (last.at !== undefined && last.had?.has(page))) return null
    last.had?.add(page)
    return last.tab
  }
  const opening: Opening = { id: event.id, tab: null, had: new Set([page]) }
  kept[OPENING] = opening
  if (!last && fromAddress && reloaded() && addressAsks()) return null
  // Asked for on purpose: the page shows it, no preview needed.
  const tab = startBrowserSession(iii, {
    ...open,
    preview: false,
    conversationId: event.conversationId ?? conversation,
  })
  opening.tab = tab
  tab.then(
    () => {
      opening.at = Date.now()
    },
    () => {
      opening.tab = null
    },
  )
  return tab
}

function reloaded(): boolean {
  const [navigation] = globalThis.performance?.getEntriesByType?.('navigation') ?? []
  return (navigation as { type?: string } | undefined)?.type === 'reload'
}

/** Whether the shell's address carries a request, which a reload sends again. */
function addressAsks(): boolean {
  return /[?&]context=/.test(globalThis.location?.hash ?? '')
}

/** Test seam. */
export function resetOpenings(): void {
  delete kept[OPENING]
}

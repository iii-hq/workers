/**
 * What a caller of `host.panels.open` asks of the browser page: a palette
 * row, a preview card, "Open in browser" in a transcript.
 */

import type { ExtensionIii, PanelContextEvent } from '@iii-dev/console-ui'
import {
  type BrowserSessionInfo,
  type BrowserSessionStart,
  listBrowserSessions,
  navigateBrowser,
  startBrowserSession,
} from '../lib/browser'
import { askChatPath, chatPaths, isPartOf } from '../lib/chat-paths'
import { localPort } from '../lib/running-servers'

export interface PanelRequest {
  /** Show this tab. */
  sessionId?: string
  /** Open a tab, on `url` or blank (`openRequested`). With `reuse`, the
   * chat's tab that is on `url` already comes to the front instead. */
  open?: { incognito: boolean; url?: string; reuse?: boolean }
  /** Show this saved set of annotations. */
  savedSet?: string
}

export function panelRequest(context: unknown): PanelRequest {
  if (!context || typeof context !== 'object' || Array.isArray(context)) return {}
  const { type, sessionId, url, key, incognito, reuse } = context as Record<string, unknown>
  const request: PanelRequest = {}
  if (typeof sessionId === 'string' && sessionId) request.sessionId = sessionId
  if (type === 'saved-set' && typeof key === 'string') request.savedSet = key
  if (type === 'new-tab') {
    request.open = { incognito: incognito === true }
    if (typeof url === 'string' && url) {
      request.open.url = url
      if (reuse === true) request.open.reuse = true
    }
  }
  return request
}

/** The tab a request leads to: a new one, or one that was there. */
export type OpenedTab = Pick<BrowserSessionStart, 'session_id'>

/** The last request a tab was opened for, over all pages. */
interface Opening {
  id: number
  tab: Promise<OpenedTab | null> | null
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
/** The links on their way to a tab, by chat and address. */
const LINKS = Symbol.for('iii.browser-ui.opening-links')
const kept = globalThis as {
  [OPENING]?: Opening
  [LINKS]?: Map<string, Promise<OpenedTab | null>>
}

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
): Promise<OpenedTab | null> | null {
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
  const conversationId = event.conversationId ?? conversation
  const { reuse, ...options } = open
  const start = () =>
    startBrowserSession(iii, { ...options, preview: false, conversationId })
  const tab = reuse && open.url ? linkTab(iii, open.url, conversationId, start) : start()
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

/**
 * The tab for a link: the one on its address already, else a new one. Until
 * that one has answered it is on no address yet, so a second click on the link
 * gets it from here.
 */
function linkTab(
  iii: ExtensionIii,
  url: string,
  conversation: string | null,
  start: () => Promise<OpenedTab | null>,
): Promise<OpenedTab | null> {
  const links = (kept[LINKS] ??= new Map())
  const link = JSON.stringify([conversation, hrefOf(url)])
  const opening = links.get(link)
  if (opening) return opening
  const tab = tabAt(iii, url, conversation).then((there) => {
    if (!there) return start()
    // On its address, but that didn't load: a click on the link tries again.
    // Not where the worker does so by itself. The page shows what comes of it.
    if (there.unreachable && !there.awaited?.trying)
      navigateBrowser(iii, there.session_id, url).catch(() => {})
    return there
  })
  links.set(link, tab)
  const settled = () => {
    links.delete(link)
  }
  tab.then(settled, settled)
  return tab
}

/** The chat's tab that is on `url`, asleep or not. Never a private one: what
 * is done there was meant to stay apart from links. A list that can't be read
 * is no reason not to open the link. */
async function tabAt(
  iii: ExtensionIii,
  url: string,
  conversation: string | null,
): Promise<BrowserSessionInfo | null> {
  try {
    const tabs = await listBrowserSessions(iii)
    const at = hrefOf(url)
    const local = localPort(url) !== null
    const matching = tabs.filter(
      (tab) => hrefOf(tab.url) === at && !tab.incognito && !(local && tab.other_localhost),
    )
    if (!conversation) return matching[0] ?? null
    const own = matching.find((tab) => tab.conversation_id === conversation)
    if (own) return own
    // The strip also shows tabs opened by this chat's side chats and sub-agents.
    const ids = matching.flatMap((tab) => tab.conversation_id || [])
    await Promise.all(ids.map((id) => askChatPath(iii, id)))
    const paths = chatPaths()
    return (
      matching.find(
        (tab) => tab.conversation_id && isPartOf(tab.conversation_id, conversation, paths),
      ) ?? null
    )
  } catch {
    return null
  }
}

function hrefOf(url: string): string {
  try {
    return new URL(url).href
  } catch {
    return url
  }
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
  delete kept[LINKS]
}

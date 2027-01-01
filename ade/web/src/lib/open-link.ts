/**
 * Where a web link opens: in the person's own browser, or in iii's (the
 * `browser` worker's page beside the chat). Every link of a chat asks here.
 *
 * It is decided before the click ends: a window opened later, after an answer
 * from a worker, is what pop-up blockers stop. So a link goes to iii's browser
 * only while its page is registered.
 */

import { useSyncExternalStore } from 'react'
import { standaloneRouteFromHash } from '@/hooks/use-hash-route'
import { requestPanelOpen } from '@/lib/panel-context'
import { getExtPage, type RegisteredPage } from '@/lib/ui-slots'

export type LinkBrowser = 'own' | 'iii'

/** What the person chose in Settings. `own` leaves `localhost` to iii's
 * browser; `own-all` doesn't, for whoever reads the chat where iii runs. */
export type LinkChoice = LinkBrowser | 'own-all'

export const LINK_CHOICES: readonly LinkChoice[] = ['own', 'own-all', 'iii']

export const DEFAULT_LINK_CHOICE: LinkChoice = 'own'

/** The page the `browser` worker registers. */
export const BROWSER_PAGE_ID = 'browser'

const KEY = 'iii-link-browser'
const CHANGE_EVENT = 'iii:link-browser'

/** What the person chose; per browser, like the theme. Read from storage at
 * the click, so the first one after a reload is right too. */
export function loadLinkChoice(): LinkChoice {
  try {
    const saved = localStorage.getItem(KEY)
    return (
      LINK_CHOICES.find((choice) => choice === saved) ?? DEFAULT_LINK_CHOICE
    )
  } catch {
    return DEFAULT_LINK_CHOICE
  }
}

export function saveLinkChoice(choice: LinkChoice): void {
  try {
    localStorage.setItem(KEY, choice)
  } catch {
    // best-effort persistence
  }
  window.dispatchEvent(new Event(CHANGE_EVENT))
}

function subscribe(onChange: () => void): () => void {
  // Another tab's change arrives as a storage event; this tab's as ours.
  const onStorage = (event: StorageEvent) => {
    if (event.key === KEY) onChange()
  }
  window.addEventListener(CHANGE_EVENT, onChange)
  window.addEventListener('storage', onStorage)
  return () => {
    window.removeEventListener(CHANGE_EVENT, onChange)
    window.removeEventListener('storage', onStorage)
  }
}

export function useLinkChoice(): LinkChoice {
  return useSyncExternalStore(
    subscribe,
    loadLinkChoice,
    () => DEFAULT_LINK_CHOICE,
  )
}

function webUrl(url: string): URL | null {
  try {
    const parsed = new URL(url)
    return parsed.protocol === 'http:' || parsed.protocol === 'https:'
      ? parsed
      : null
  } catch {
    return null
  }
}

/** `localhost` in a chat is the machine the engine and its agents run on,
 * whichever device the person reads the chat on. */
export function isEngineLocalhost(url: string): boolean {
  const host = webUrl(url)?.hostname.replace(/\.$/, '')
  return (
    host !== undefined &&
    (host === 'localhost' ||
      host.endsWith('.localhost') ||
      host === '0.0.0.0' ||
      /^127(\.\d+){3}$/.test(host) ||
      host === '[::1]' ||
      host === '[::]' ||
      // 127.x written as IPv6.
      /^\[::ffff:7f[\da-f]{2}:[\da-f]{1,4}\]$/.test(host))
  )
}

/** The browser page takes an address since it belongs to a chat; an older
 * worker's opens a blank tab whatever it is asked for. */
export function opensAddresses(
  page: Pick<RegisteredPage, 'belongsTo'> | undefined,
): boolean {
  return page?.belongsTo === 'chat'
}

/** Whether iii's browser can take `url` right now. A page that stands alone
 * (`#/worker/…`, `#/traces`) has no workspace to show it in. */
export function canOpenInIii(url: string): boolean {
  return (
    webUrl(url) !== null &&
    opensAddresses(getExtPage(BROWSER_PAGE_ID)) &&
    standaloneRouteFromHash(window.location.hash) === null
  )
}

/** The part of a mouse event that matters; a React or a DOM one fits. */
export type LinkClick = Pick<
  MouseEvent,
  'button' | 'metaKey' | 'ctrlKey' | 'shiftKey' | 'altKey'
>

/** Where this click on `url` goes. Any other button and any modifier is the
 * person's own browser, as they know it from every other page. */
export function linkOpensIn(url: string, click?: LinkClick): LinkBrowser {
  if (
    click &&
    (click.button !== 0 ||
      click.metaKey ||
      click.ctrlKey ||
      click.shiftKey ||
      click.altKey)
  )
    return 'own'
  if (!canOpenInIii(url)) return 'own'
  const choice = loadLinkChoice()
  if (choice === 'own') return isEngineLocalhost(url) ? 'iii' : 'own'
  return choice === 'iii' ? 'iii' : 'own'
}

/** In iii's browser, for the chat the person is using. `reuse` lets the page
 * bring the chat's tab that is on this address already to the front. */
export function openInIii(url: string): void {
  requestPanelOpen({
    pageId: BROWSER_PAGE_ID,
    context: { type: 'new-tab', url, reuse: true },
  })
}

export function openInOwn(url: string): void {
  window.open(url, '_blank', 'noopener,noreferrer')
}

/** For a control that is no link by itself: a button, a menu's row. */
export function openLink(url: string, click?: LinkClick): void {
  if (linkOpensIn(url, click) === 'iii') openInIii(url)
  else openInOwn(url)
}

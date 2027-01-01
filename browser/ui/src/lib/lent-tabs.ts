/**
 * The browser's tabs as the panel's row shows them: plain text and an icon the
 * worker read itself, never an element of ours or an address to load.
 */

import type { LentMenuItem, LentTab } from '@iii-dev/console-ui'
import type { BrowserSessionInfo } from './browser'

const READ_ICON = /^data:(image\/|application\/octet-stream)/i
const UNTYPED = /^data:application\/octet-stream/i

function hostOf(url: string): string {
  try {
    return new URL(url).host
  } catch {
    return ''
  }
}

/** What the tab reads: the page title, else its host, else "New tab". */
export function tabLabel(tab: Pick<BrowserSessionInfo, 'title' | 'url'>): string {
  const title = tab.title?.trim()
  if (title) return title
  if (!tab.url || tab.url === 'about:blank') return 'New tab'
  return hostOf(tab.url) || tab.url
}

/** The favicon when it may be shown. Only an icon the worker read itself (a
 * `data:` URL): an address, which older workers send, would be loaded from the
 * viewer's own machine and tell that site who is watching. */
export function readIcon(src: string | undefined): string | undefined {
  return src && READ_ICON.test(src) ? src : undefined
}

function stateOf(
  tab: BrowserSessionInfo,
  loading: ReadonlySet<string>,
  waiting: ReadonlySet<string>,
): LentTab['state'] {
  // One that waits for a person says so first: nothing goes on there without them.
  const asked = tab.holder?.kind === 'asked' || (tab.asks ?? 0) > 0
  if (asked || waiting.has(tab.session_id)) return 'waiting'
  if (loading.has(tab.session_id)) return 'loading'
  return tab.active === false ? 'asleep' : undefined
}

const HINTS = {
  waiting: 'Waits for you',
  agent: 'An agent works here',
  person: 'You have this page',
  asleep: 'Asleep',
}

/** The page's tabs, in their order. `noteOf` says whose tab it is when it isn't
 * the chat's own. */
export function lentTabs<T extends BrowserSessionInfo>(
  tabs: readonly T[],
  loading: ReadonlySet<string> = new Set(),
  waiting: ReadonlySet<string> = new Set(),
  noteOf: (tab: T) => string | null = () => null,
): LentTab[] {
  return tabs.map((tab) => {
    const state = stateOf(tab, loading, waiting)
    const kind = tab.holder?.kind
    const mark = kind === 'agent' || kind === 'person' ? kind : undefined
    const said = state === 'waiting' ? state : (mark ?? (state === 'asleep' ? state : undefined))
    // The row shows pictures only; some sites send their icon without its type.
    const icon = tab.incognito
      ? undefined
      : readIcon(tab.favicon)?.replace(UNTYPED, 'data:image/x-icon')
    const hint = [said && HINTS[said], noteOf(tab)].filter(Boolean).join(' · ')
    return {
      id: tab.session_id,
      title: tabLabel(tab),
      ...(icon && { icon }),
      glyph: tab.incognito ? 'private' : 'globe',
      ...(state && { state }),
      ...(mark && { mark }),
      ...(hint && { hint }),
    }
  })
}

/** A tab's right-click menu. What it holds is reachable elsewhere too: a finger
 * has no such menu. */
export function tabMenu(
  tabs: readonly BrowserSessionInfo[],
  id: string,
  does: { close: (ids: string[]) => void; copy: (url: string) => void },
): LentMenuItem[] {
  const at = tabs.findIndex((tab) => tab.session_id === id)
  const tab = tabs[at]
  if (!tab) return []
  const idsOf = (list: readonly BrowserSessionInfo[]) => list.map((t) => t.session_id)
  const others = idsOf(tabs.filter((t) => t.session_id !== id))
  const right = idsOf(tabs.slice(at + 1))
  const hasAddress = tab.url !== '' && tab.url !== 'about:blank'
  return [
    { id: 'close', label: 'Close', run: () => does.close([id]) },
    {
      id: 'close-others',
      label: 'Close others',
      disabled: others.length === 0,
      run: () => does.close(others),
    },
    {
      id: 'close-right',
      label: 'Close to the right',
      disabled: right.length === 0,
      run: () => does.close(right),
    },
    {
      id: 'copy-address',
      label: 'Copy address',
      separated: true,
      disabled: !hasAddress,
      run: () => does.copy(tab.url),
    },
  ]
}

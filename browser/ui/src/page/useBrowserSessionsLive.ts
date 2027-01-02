import type { Host } from '@iii-dev/console-ui'
import { useWorkerLive } from '@iii-dev/console-ui/hooks'
import { useId, useState } from 'react'
import { BROWSER_LIFECYCLE_FUNCTION_IDS, BROWSER_SESSIONS_LIST_FUNCTION_ID, type BrowserSessionInfo } from '../lib/browser'
import { readBrowserSessions } from '../lib/handoffs'

/**
 * Live tab feed for the browser page: `browser::sessions::list`, re-read on
 * every call of `browser::on-session-started`, `on-session-stopped`,
 * `on-session-updated` and `on-navigated`, observed through the shared
 * `useWorkerLive`. Nothing runs on a timer: a title the page sets after it
 * loaded arrives through `on-session-updated` (the worker watches the page's
 * title), and without live observers the list is re-read when the person
 * comes back to the tab.
 */

export type BrowserTab = Pick<BrowserSessionInfo, 'session_id' | 'url' | 'active' | 'title' | 'favicon' | 'incognito'>

export interface BrowserSessionsLive {
  sessions: BrowserTab[]
  details: BrowserSessionInfo[]
  fresh: boolean
  loading: boolean
  error: string | null
  /** True while updates arrive through the observers. */
  live: boolean
  refresh: () => void
}

const EMPTY: BrowserSessionInfo[] = []

// Titles, full addresses and handoff instructions can include sign-in details.
function overview(sessions: BrowserSessionInfo[]): BrowserTab[] {
  return sessions
    .filter((tab) => !tab.incognito)
    .map(({ session_id, url }) => {
      let origin = ''
      try {
        const address = new URL(url)
        if (address.protocol === 'https:' || address.protocol === 'http:') origin = address.origin
      } catch {
        // No site name for a non-URL.
      }
      return { session_id, url: origin }
    })
}

export function useBrowserSessionsLive(host: Host): BrowserSessionsLive {
  const instance = useId()
  // Only the pane that made a read has its full answer.
  const [answers] = useState(() => new WeakMap<BrowserTab[], BrowserSessionInfo[]>())
  const { data, fresh, loading, error, live, refresh } = useWorkerLive({
    iii: host.iii,
    sources: BROWSER_LIFECYCLE_FUNCTION_IDS,
    remember: [BROWSER_SESSIONS_LIST_FUNCTION_ID],
    fetch: async () => {
      const sessions = await readBrowserSessions(host.iii)
      const tabs = overview(sessions)
      answers.set(tabs, sessions)
      return tabs
    },
    handlerId: `iii::browser-ui::lifecycle::${instance}`,
  })
  const details = data && answers.get(data)
  return { sessions: details ?? data ?? EMPTY, details: details ?? EMPTY, fresh, loading, error, live, refresh }
}

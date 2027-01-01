/**
 * The line over a page from a server on this machine: the server isn't up yet
 * and the tab waits for it (the worker does the waiting, see `awaited`), or it
 * went away under the page. The page itself is left alone, with whatever was
 * typed into it: once the server is back, the person reloads.
 */

import { Button, type Host, StatusPanel } from '@iii-dev/console-ui'
import { useEffect, useState } from 'react'
import type { BrowserSessionInfo } from '../lib/browser'
import { cn } from '../lib/cn'
import { localPort, type RunningServer, useRunningServers } from '../lib/running-servers'
import { type ServerNews, serverNews } from './server-news'

/** The page a tab shows, and who listened on its port when it was first seen
 * there. */
interface Origin {
  loadedMs: number
  port: number
  servers: readonly RunningServer[]
}

/** By tab, so that a look at another tab doesn't lose it. */
const origins = new Map<string, Origin>()

/**
 * Each page is compared with the server it came from. The worker says when the
 * page was loaded, also while nobody looked; what was known of an earlier page,
 * or of another port, says nothing about this one.
 */
function useServerNews(host: Host, session: BrowserSessionInfo, on: boolean): ServerNews | null {
  const { session_id: sessionId, loaded_ms: loadedMs = 0 } = session
  // Asleep there is no page, and while the tab waits it is Chromium's own.
  const page = session.active !== false && !session.awaited && !session.other_localhost
  const port = page ? localPort(session.url) : null
  const servers = useRunningServers(host.iii, on && port !== null)
  const [known, setKnown] = useState(() => origins.get(sessionId))
  const origin = known?.loadedMs === loadedMs && known.port === port ? known : undefined
  const now = servers?.filter((server) => server.port === port)
  useEffect(() => {
    const there = servers?.filter((server) => server.port === port)
    // A server the list never had (in a container, slower to show up than its
    // page) is none that went away.
    if (origin || port === null || !there?.length) return
    const next = { loadedMs, port, servers: there }
    origins.set(sessionId, next)
    setKnown(next)
  }, [origin, servers, sessionId, loadedMs, port])
  return origin && now ? serverNews(origin.servers, now) : null
}

/** `localhost:5173`, as it stands in the address. */
function serverName(url: string): string {
  try {
    return new URL(url).host
  } catch {
    return url
  }
}

export interface ServerWords {
  headline: string
  detail: string
  action?: 'Try again' | 'Open' | 'Reload'
}

/** What the line says; null when there is nothing to say. */
export function serverWords(
  session: Pick<BrowserSessionInfo, 'url' | 'awaited'>,
  news: ServerNews | null,
): ServerWords | null {
  const { awaited } = session
  if (awaited) {
    const server = serverName(awaited.url)
    if (awaited.form_sent)
      return {
        headline: `Nothing answered on ${server}`,
        detail: 'A form was being sent there. The page opens without it, and it is not sent again.',
        action: 'Open',
      }
    return awaited.trying
      ? {
          headline: `Nothing answers on ${server} yet`,
          detail: 'The page opens by itself as soon as something does.',
        }
      : {
          headline: `Nothing answered on ${server} for 5 minutes`,
          detail: 'This tab has stopped trying.',
          action: 'Try again',
        }
  }
  const server = serverName(session.url)
  if (news === 'gone')
    return {
      headline: `The server on ${server} is gone`,
      detail: 'The page stays as it is. You will see here when the server is back.',
    }
  if (news === 'back')
    return {
      headline: `The server on ${server} is back`,
      detail: 'Reload for its page as it is now. What you typed into this one is lost then.',
      action: 'Reload',
    }
  if (news === 'other')
    return {
      headline: `Another program is on ${server} now`,
      detail: 'The page stays as it is. Its own server is gone.',
    }
  return null
}

export function ServerBar({
  host,
  session,
  on,
  onOpen,
  onReload,
}: {
  host: Host
  session: BrowserSessionInfo
  /** The page is on screen. */
  on: boolean
  onOpen: (url: string) => void
  onReload: () => void
}) {
  const news = useServerNews(host, session, on)
  const words = serverWords(session, news)
  const { awaited } = session
  // The line is there before its words: a screen reader reads what changes in
  // it, not one that comes with them.
  return (
    <div
      className={cn('br-ui-server', words ? 'br-ui-banner' : 'br-ui-visually-hidden')}
      role="status"
    >
      {words ? (
        <StatusPanel
          variant={news === 'back' && !awaited ? 'success' : 'info'}
          headline={words.headline}
          detail={words.detail}
        />
      ) : null}
      {words?.action ? (
        <Button
          variant="secondary"
          size="sm"
          onClick={() => (awaited ? onOpen(awaited.url) : onReload())}
        >
          {words.action}
        </Button>
      ) : null}
    </div>
  )
}

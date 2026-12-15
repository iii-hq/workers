/**
 * Downloads for the selected session: what a browser's downloads panel
 * shows. Seeded from `browser::downloads::list`, refreshed on every call of
 * `browser::on-download-changed` for the session. Each row can go to the
 * chat, save to disk, or be removed.
 */

import {
  EmptyState,
  type Host,
  IconButton,
  StatusPanel,
} from '@iii-dev/console-ui'
import { formatBytes } from '@iii-dev/console-ui/format'
import { Download, MessageSquarePlus, X } from '@iii-workers/icons'
import { useCallback, useEffect, useRef, useState } from 'react'
import {
  BROWSER_ON_DOWNLOAD_CHANGED_FUNCTION_ID,
  type BrowserDownload,
  downloadFile,
  errorMessage,
  formatTime,
  listBrowserDownloads,
  readBrowserDownload,
  removeBrowserDownload,
} from '../lib/browser'
import { useBrowserSessionEvent } from '../lib/events'

const DOWNLOADS_FEED_FN = 'iii::browser-ui::downloads-feed'

function downloadStatusText(d: BrowserDownload, pct: number): string {
  if (d.state === 'in_progress') return `Downloading… ${pct}%`
  if (d.state === 'canceled') return 'Canceled'
  return formatBytes(d.received_bytes)
}

interface DownloadsPanelProps {
  host: Host
  sessionId: string
  enabled: boolean
}

export function DownloadsPanel({
  host,
  sessionId,
  enabled,
}: DownloadsPanelProps) {
  const [downloads, setDownloads] = useState<BrowserDownload[]>([])
  const [error, setError] = useState<string | null>(null)
  // Stale guard: a response for the previous session must not land in the
  // next one's list after a quick session switch.
  const refreshRevRef = useRef(0)
  const refresh = useCallback(() => {
    const revision = ++refreshRevRef.current
    void listBrowserDownloads(host.iii, sessionId)
      .then((list) => {
        if (revision !== refreshRevRef.current) return
        setDownloads(list)
        setError(null)
      })
      .catch((e: unknown) => {
        if (revision === refreshRevRef.current) setError(errorMessage(e))
      })
  }, [host, sessionId])
  useEffect(() => {
    setError(null)
    setDownloads([])
    refresh()
    return () => {
      refreshRevRef.current += 1
    }
  }, [refresh])
  useBrowserSessionEvent({
    host,
    enabled,
    functionId: BROWSER_ON_DOWNLOAD_CHANGED_FUNCTION_ID,
    sessionId,
    fnId: DOWNLOADS_FEED_FN,
    onEvent: () => refresh(),
  })

  const canSendToChat = typeof host.chat?.compose === 'function'
  const sendToChat = useCallback(
    (guid: string) => {
      void readBrowserDownload(host.iii, sessionId, guid)
        .then((result) => {
          if (result) host.chat?.compose?.({ files: [result.file] })
        })
        .catch((e: unknown) => setError(errorMessage(e)))
    },
    [host, sessionId],
  )
  const save = useCallback(
    (guid: string) => {
      void readBrowserDownload(host.iii, sessionId, guid)
        .then((result) => {
          if (result) downloadFile(result.file)
        })
        .catch((e: unknown) => setError(errorMessage(e)))
    },
    [host, sessionId],
  )
  const remove = useCallback(
    (guid: string) => {
      void removeBrowserDownload(host.iii, sessionId, guid)
        .then(refresh)
        .catch((e: unknown) => setError(errorMessage(e)))
    },
    [host, sessionId, refresh],
  )

  if (error) {
    return (
      <div className="br-ui-panel-body">
        <StatusPanel variant="alert" headline="Downloads failed" detail={error} />
      </div>
    )
  }
  if (downloads.length === 0) {
    return (
      <div className="br-ui-panel-body">
        <EmptyState
          title="Nothing downloaded yet"
          description="Files this tab downloads are listed here; send them to the chat or save them."
        />
      </div>
    )
  }
  return (
    <ul className="br-ui-downloads" aria-label="downloads">
      {downloads.map((d) => {
        const done = d.state === 'completed'
        const pct =
          d.total_bytes > 0
            ? Math.round((d.received_bytes / d.total_bytes) * 100)
            : 0
        return (
          <li key={d.guid} className="br-ui-download-row">
            <Download size={16} aria-hidden className="br-ui-download-icon" />
            <div className="br-ui-download-main">
              <span className="br-ui-download-name" title={d.file_name}>
                {d.file_name}
              </span>
              <span className="br-ui-download-meta">
                {downloadStatusText(d, pct)}
                <span aria-hidden> · </span>
                {formatTime(Math.floor(d.started_ms / 1000))}
              </span>
              {d.state === 'in_progress' ? (
                <span className="br-ui-download-bar" aria-hidden>
                  <span
                    className="br-ui-download-bar-fill"
                    style={{ width: `${pct}%` }}
                  />
                </span>
              ) : null}
            </div>
            <span className="br-ui-download-actions">
              <IconButton
                label={`send ${d.file_name} to chat`}
                onClick={() => sendToChat(d.guid)}
                disabled={!done || !canSendToChat}
              >
                <MessageSquarePlus size={16} aria-hidden />
              </IconButton>
              <IconButton
                label={`save ${d.file_name}`}
                onClick={() => save(d.guid)}
                disabled={!done}
              >
                <Download size={16} aria-hidden />
              </IconButton>
              <IconButton
                label={`remove ${d.file_name}`}
                onClick={() => remove(d.guid)}
              >
                <X size={16} aria-hidden />
              </IconButton>
            </span>
          </li>
        )
      })}
    </ul>
  )
}

/**
 * The downloads in `list` that `seen` did not have. `seen` null means the
 * tab's first list: what it already downloaded is history, not news.
 */
export function newDownloadGuids(
  seen: ReadonlySet<string> | null,
  list: readonly BrowserDownload[],
): string[] {
  if (seen === null) return []
  return list.filter((d) => !seen.has(d.guid)).map((d) => d.guid)
}

/**
 * How many downloads the tab has, live. `onNew` runs when one begins after
 * the first list loaded (from the address bar or a link in the page), so the
 * tab can show it the way a browser's download bubble does.
 */
export function useDownloadCount(
  host: Host,
  sessionId: string,
  enabled: boolean,
  onNew?: (guids: string[]) => void,
): number {
  const [count, setCount] = useState(0)
  const onNewRef = useRef(onNew)
  onNewRef.current = onNew
  const seenRef = useRef<ReadonlySet<string> | null>(null)
  // Stale guard: a list for the previous session must not count as news in
  // the next one.
  const revisionRef = useRef(0)
  const refresh = useCallback(() => {
    const revision = revisionRef.current
    void listBrowserDownloads(host.iii, sessionId)
      .then((list) => {
        if (revision !== revisionRef.current) return
        const fresh = newDownloadGuids(seenRef.current, list)
        seenRef.current = new Set(list.map((d) => d.guid))
        setCount(list.length)
        if (fresh.length > 0) onNewRef.current?.(fresh)
      })
      .catch(() => {})
  }, [host, sessionId])
  useEffect(() => {
    revisionRef.current += 1
    seenRef.current = null
    setCount(0)
    refresh()
  }, [refresh])
  useBrowserSessionEvent({
    host,
    enabled,
    functionId: BROWSER_ON_DOWNLOAD_CHANGED_FUNCTION_ID,
    sessionId,
    fnId: `${DOWNLOADS_FEED_FN}-count`,
    onEvent: () => refresh(),
  })
  return count
}

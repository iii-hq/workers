import type { Host } from '@iii-dev/console-ui'
import { useEffect, useRef, useState } from 'react'
import { LiveStream, type LiveStreamStatus } from '../lib/live-stream'

/**
 * The WebRTC live view of the selected tab (see `lib/live-stream.ts`), or
 * nothing when the worker streams it over the screencast. One stream per
 * mounted pane and tab: it starts on mount, tab switch and wake, and stops
 * on unmount. Re-renders only when the status moves, never per frame.
 *
 * `localStorage['iii.browser.live-view'] = 'screencast'` keeps this pane on
 * the screencast whatever the worker allows (an A/B switch for comparing
 * the two by hand).
 */

const OVERRIDE_KEY = 'iii.browser.live-view'

/** Worker answers that mean "this worker streams over the screencast":
 * remembered for a minute, so tab switches do not ask again each time. */
const UNAVAILABLE_TTL_MS = 60_000
const unavailableUntil = new WeakMap<object, number>()

function screenScale(): number {
  const dpr = typeof window === 'undefined' ? 1 : window.devicePixelRatio || 1
  return Math.min(2, Math.max(1, dpr))
}

function forcedScreencast(): boolean {
  try {
    return globalThis.localStorage?.getItem(OVERRIDE_KEY) === 'screencast'
  } catch {
    return false
  }
}

export interface LiveStreamState {
  /** The stream while it is worth showing (connecting, live, reconnecting). */
  stream: LiveStream | null
  status: LiveStreamStatus | 'off'
  /** Frames are on screen: the screencast can stop. */
  live: boolean
}

export function useLiveStream(
  host: Host,
  sessionId: string | null,
  enabled: boolean,
  /** Bump when the tab's page was reopened (wake): a new stream is needed. */
  wakeToken = 0,
  onCursor?: (cursor: string) => void,
): LiveStreamState {
  const [state, setState] = useState<{ stream: LiveStream | null; status: LiveStreamStatus | 'off' }>({
    stream: null,
    status: 'off',
  })
  const viewerIdRef = useRef<string>(
    globalThis.crypto?.randomUUID?.() ?? `pane-${Math.random().toString(36).slice(2)}`,
  )
  const onCursorRef = useRef(onCursor)
  onCursorRef.current = onCursor

  // biome-ignore lint/correctness/useExhaustiveDependencies: wakeToken restarts the stream on purpose
  useEffect(() => {
    const key = host.iii as unknown as object
    if (
      !enabled ||
      !sessionId ||
      forcedScreencast() ||
      typeof RTCPeerConnection === 'undefined' ||
      (unavailableUntil.get(key) ?? 0) > Date.now()
    ) {
      setState({ stream: null, status: 'off' })
      return
    }
    const stream: LiveStream = new LiveStream({
      iii: host.iii,
      sessionId,
      viewerId: viewerIdRef.current,
      scale: screenScale,
      onCursor: (cursor) => onCursorRef.current?.(cursor),
      onStatus: (status, detail) => {
        if (status === 'unavailable' && detail && /set to screencast|not loaded/.test(detail)) {
          unavailableUntil.set(key, Date.now() + UNAVAILABLE_TTL_MS)
        }
        setState((current) =>
          current.stream === stream ? { stream, status } : current,
        )
      },
    })
    setState({ stream, status: 'connecting' })
    void stream.start()
    return () => {
      stream.stop()
    }
  }, [host, sessionId, enabled, wakeToken])

  const { stream, status } = state
  const showing = status === 'connecting' || status === 'live' || status === 'reconnecting'
  return {
    stream: showing ? stream : null,
    status,
    live: status === 'live' || status === 'reconnecting',
  }
}

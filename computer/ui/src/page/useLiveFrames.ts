import type { Host } from '@iii-dev/console-ui'
import { useEffect, useId, useState } from 'react'
import {
  ON_FRAME_CHANGED_FUNCTION_ID,
  readFrame,
  startScreencast,
  stopScreencast,
  takeScreenshot,
} from '../lib/computer'
import { createFrameFollower, parseFrameChange } from '../lib/frameFollower'

/**
 * Live desktop for the selected session, notify-then-fetch: the worker keeps
 * only the newest frame per session and calls `computer::on-frame-changed`
 * (observed with args `{ session_id }`, small image-free event) after each
 * one; this hook reads the frame with `computer::frame`. No polling.
 *
 * Order on open: observe first, `screencast::start`, then one `computer::frame`
 * read (the initial paint; notifications only cover frames produced after
 * the observer). A `computer::screenshot` is the last-resort first paint when
 * the screencast cannot start. Each notification marks the view dirty; the
 * follower runs at most one read at a time and skips intermediate frames, so
 * a slow tab never queues frames (see lib/frameFollower). After a
 * reconnect it reads again (notifications missed while away are gone, the
 * stored frame is not), and every few seconds it checks for a frame whose
 * notification or read was lost (a still screen announces nothing more, so
 * nothing else would catch up). A read that finds the screencast stopped (it
 * stops by itself when nobody followed it for 10 s, as through a long
 * disconnect) starts it again. `screencast::stop` runs on unmount and session
 * switch (idempotent), and while the browser tab is hidden: a phone that
 * locks or switches apps stops costing the desktop its captures, and the
 * last picture stays until the tab is back and the screencast restarts.
 *
 * The handler id carries the `iii::` prefix so per-frame invocations stay
 * span-suppressed and out of the trace feed; the per-mount instance id keeps
 * two hook instances from colliding.
 */

/** How often a followed desktop is checked for a frame that was missed. */
const CHECK_MS = 3000

export interface LiveFrame {
  dataUrl: string
  /** Desktop pixel size the image maps to (the `act` coordinate space). */
  width: number
  height: number
}

export interface LiveViewState {
  frame: LiveFrame | null
  /** No image yet for the current session. */
  loading: boolean
  error: string | null
  /** The page's connection to the engine is up: frames arrive, acts go out. */
  connected: boolean
}

/** The browser tab is shown (not in the background, not a locked phone). */
function usePageVisible(): boolean {
  const [visible, setVisible] = useState(
    () =>
      typeof document === 'undefined' || document.visibilityState !== 'hidden',
  )
  useEffect(() => {
    const update = () => setVisible(document.visibilityState !== 'hidden')
    document.addEventListener('visibilitychange', update)
    return () => document.removeEventListener('visibilitychange', update)
  }, [])
  return visible
}

export function useLiveFrames(
  host: Host,
  sessionId: string | null,
  enabled: boolean,
): LiveViewState {
  const [frame, setFrame] = useState<LiveFrame | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [connected, setConnected] = useState(true)
  const instanceId = useId().replace(/[^a-zA-Z0-9]/g, '')
  // Frames flow only while asked for and while the tab is shown.
  const visible = usePageVisible()
  const streaming = enabled && visible

  // The listener fires at once with the current state, then on each change.
  useEffect(
    () =>
      host.iii.addConnectionStateListener((state) =>
        setConnected(state === 'connected'),
      ),
    [host],
  )

  // The stale image never bleeds into a newly selected session: this resets
  // on session change only.
  useEffect(() => {
    setFrame(null)
    setError(null)
  }, [sessionId])

  useEffect(() => {
    if (!streaming || !sessionId) return
    let cancelled = false
    // Retained like `started` below, so teardown stops only after it.
    let restarted: Promise<unknown> = Promise.resolve()
    let restarting = false
    // The screencast started for this viewer: only then can it stop under
    // it (a desktop that cannot stream at all is not retried).
    let streamed = false

    const follower = createFrameFollower({
      sessionId,
      read: async (since) => {
        const res = await readFrame(host.iii, sessionId, since)
        if (streamed && res && !res.active && !restarting && !cancelled) {
          // The screencast stopped under this viewer: start it again.
          restarting = true
          restarted = startScreencast(host.iii, sessionId)
            .then(() => {
              if (!cancelled) void follower.resync()
            })
            .catch(() => {})
            .finally(() => {
              restarting = false
            })
        }
        return res
      },
      apply: (f) => {
        if (cancelled) return
        setFrame({
          dataUrl: `data:${f.mime};base64,${f.data}`,
          width: f.width,
          height: f.height,
        })
        setError(null)
      },
    })

    // 1. Observe first, so no frame stored after the initial read is missed.
    const offs: Array<() => void> = []
    const localFnId = `iii::computer-ui::frames::${instanceId}`
    try {
      offs.push(
        host.iii.on(localFnId, (payload: unknown) => {
          const note = parseFrameChange(payload)
          if (note) follower.notify(note)
        }),
      )
      offs.push(
        host.iii.observe(
          {
            function_id: ON_FRAME_CHANGED_FUNCTION_ID,
            args: { session_id: sessionId },
          },
          `${localFnId}::${host.iii.browserId}`,
        ),
      )
    } catch (err) {
      // The observer could not be made: the initial read is the only paint.
      // Say so; a silent catch looks like a frozen desktop.
      console.warn('[computer-ui] frame observer failed', err)
    }

    // Recovery: notifications sent while disconnected are gone, the stored
    // frame is not, so read it again once the connection is back.
    let wasConnected = true
    offs.push(
      host.iii.addConnectionStateListener((state) => {
        const connected = state === 'connected'
        if (connected && !wasConnected) void follower.resync()
        wasConnected = connected
      }),
    )

    // Retain the start so teardown can wait for it to settle before stopping;
    // otherwise a late start could reactivate the screencast after cleanup.
    const started = startScreencast(host.iii, sessionId)

    const checker = window.setInterval(() => {
      if (streamed && wasConnected) void follower.check()
    }, CHECK_MS)

    void (async () => {
      try {
        await started
      } catch (e) {
        // Screencast unavailable (permission refused, driver down): one
        // screenshot so the viewport is not blank, and surface why.
        if (cancelled) return
        const shot = await takeScreenshot(host.iii, sessionId).catch(() => null)
        if (cancelled) return
        if (shot?.dataUrl) {
          setFrame({
            dataUrl: shot.dataUrl,
            width: shot.width,
            height: shot.height,
          })
        } else {
          setError(e instanceof Error ? e.message : String(e))
        }
        return
      }
      if (cancelled) return
      streamed = true
      // 2. Initial read: the frame stored right now.
      await follower.resync()
    })()

    return () => {
      cancelled = true
      window.clearInterval(checker)
      follower.stop()
      for (const off of offs) {
        try {
          off()
        } catch {
          // already gone
        }
      }
      // Stop only after the start has settled, so the stop can never be
      // overtaken by an in-flight start reactivating the screencast.
      void Promise.allSettled([started, restarted])
        .then(() => stopScreencast(host.iii, sessionId))
        .catch(() => {})
    }
  }, [host, streaming, sessionId, instanceId])

  return { frame, loading: frame === null && error === null, error, connected }
}

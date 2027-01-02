import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { useEffect, useId, useRef, useState } from 'react'
import { type DeviceApi, fnId, frameEvent, ON_FRAME_EVENT, type TouchPoint } from '../lib/api'

export interface Screen {
  src: string
  /** Device framebuffer pixels: the coordinate space of every touch. */
  deviceWidth: number
  deviceHeight: number
}

/** Renew the watch lease this often; the worker holds it for 15s. */
const RENEW_MS = 5_000

/**
 * The live screen of one running device. `watch` starts (and every few
 * seconds renews) the worker's capture; frames then arrive as calls of
 * the worker's `on-frame-event`, observed with this tenant and udid as args
 * — the worker sends them straight to this tab, no polling and no other
 * worker in between. The observer allows one frame in flight, so a slow tab
 * drops frames instead of queueing them. One `frame` read paints
 * immediately, since the observer only carries frames produced after it.
 * Stops by itself when the lease lapses.
 */
export function useLiveScreen(host: Host, api: DeviceApi, udid: string | null, enabled: boolean, preview = false) {
  const [screen, setScreen] = useState<Screen | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [fps, setFps] = useState(0)
  const lastSeq = useRef(0)
  const arrivals = useRef<number[]>([])
  const size = useRef({ w: 0, h: 0 })
  const instance = useId().replace(/[^a-zA-Z0-9]/g, '')

  useEffect(() => {
    setScreen(null)
    setError(null)
    lastSeq.current = 0
  }, [udid])

  const apply = (data: string, seq: number, w: number, h: number) => {
    if (seq <= lastSeq.current) return
    lastSeq.current = seq
    if (w && h) size.current = { w, h }
    const now = performance.now()
    arrivals.current = [...arrivals.current.filter((t) => now - t < 1000), now]
    setScreen({
      src: `data:image/jpeg;base64,${data}`,
      deviceWidth: size.current.w,
      deviceHeight: size.current.h,
    })
    setError(null)
  }

  useEffect(() => {
    if (!enabled || !udid) return
    let cancelled = false
    const renew = async (first: boolean) => {
      try {
        const lease = await api.watch(udid, preview)
        size.current = { w: lease.device_width, h: lease.device_height }
        if (first) {
          const seed = await api.frame(udid)
          if (!cancelled && seed.frame) apply(seed.frame, seed.seq, seed.device_width, seed.device_height)
        }
      } catch (err) {
        if (!cancelled) setError(errorMessage(err))
      }
    }
    void renew(true)
    // Nobody looks at a hidden tab: the live view pauses, and an unused device
    // may be shut down.
    const timer = window.setInterval(() => {
      if (!document.hidden) void renew(false)
    }, RENEW_MS)
    const onVisible = () => {
      if (!document.hidden) void renew(true)
    }
    document.addEventListener('visibilitychange', onVisible)
    const fpsTimer = window.setInterval(() => {
      const now = performance.now()
      setFps(arrivals.current.filter((t) => now - t < 1000).length)
    }, 1000)

    const handler = `iii::device-ui::frames::${instance}`
    const offs: Array<() => void> = []
    try {
      offs.push(
        host.iii.on(handler, (payload: unknown) => {
          const f = frameEvent(payload)
          if (f && f.udid === udid && !cancelled) apply(f.data, f.seq, f.device_width, f.device_height)
        }),
      )
      offs.push(
        host.iii.observe(
          { function_id: fnId(api.worker, ON_FRAME_EVENT), args: { tenant: api.tenant, udid } },
          `${handler}::${host.iii.browserId}`,
          { max_in_flight: 1 },
        ),
      )
    } catch (err) {
      setError(`live view unavailable: ${errorMessage(err)}`)
    }
    return () => {
      cancelled = true
      window.clearInterval(timer)
      window.clearInterval(fpsTimer)
      document.removeEventListener('visibilitychange', onVisible)
      for (const off of offs) off()
    }
    // biome-ignore lint/correctness/useExhaustiveDependencies: apply only touches refs and setters
  }, [host, api, udid, enabled, preview, instance])

  return { screen, error, fps }
}

/** Asked when an input's turn comes: whether it may still go out. */
export type May = () => Promise<boolean>

type Job = ({ kind: 'move'; point: TouchPoint } | { kind: 'call'; run: () => Promise<unknown> }) & { may?: May }

/**
 * Every input to one device goes through one queue, one call in flight
 * at a time, so a touch-up can never overtake its last move and typing
 * stays in order. Pending moves coalesce (the newest wins); nothing else
 * is dropped, but for what may not go out any more.
 */
export function createInputQueue(api: DeviceApi, udid: string, onError: (message: string) => void) {
  const jobs: Job[] = []
  let busy = false

  const pump = async () => {
    if (busy) return
    busy = true
    while (jobs.length > 0) {
      const job = jobs.shift() as Job
      try {
        if (job.may && !(await job.may())) continue
        await (job.kind === 'move' ? api.touch(udid, job.point) : job.run())
      } catch (err) {
        onError(errorMessage(err))
      }
    }
    busy = false
  }

  return {
    touch(point: TouchPoint, may?: May) {
      const last = jobs[jobs.length - 1]
      if (point.phase === 'move' && last?.kind === 'move') last.point = point
      else if (point.phase === 'move') jobs.push({ kind: 'move', point, may })
      else jobs.push({ kind: 'call', run: () => api.touch(udid, point), may })
      void pump()
    },
    run(run: () => Promise<unknown>, may?: May) {
      jobs.push({ kind: 'call', run, may })
      void pump()
    },
  }
}

export type InputQueue = ReturnType<typeof createInputQueue>

import type { Host } from '@iii-dev/console-ui'
import { errorMessage } from '@iii-dev/console-ui/format'
import { type RefObject, useEffect, useRef, useState } from 'react'
import type { DeviceApi, WorkerId } from '../lib/api'
import { type Paint, play } from '../remote/video'
import { type InputQueue, type Screen, useLiveScreen } from './live'

const AGAIN_MS = 1_000
/** After an end the worker wanted. It still puts the old one away for a moment. */
const WANTED_MS = 300
const LOCKED_MS = 3_000
const BREAK_WINDOW_MS = 15_000

export function canPlay(worker: WorkerId) {
  return worker === 'android' && typeof VideoDecoder === 'function'
}

// Read the canvas at each phase, even when the finger went down before a turn.
export function screenInput(input: InputQueue | null, canvas?: RefObject<HTMLCanvasElement | null>): InputQueue | null {
  if (!input || !canvas) return input
  return {
    run: input.run,
    touch(point) {
      const target = canvas.current
      if (!target) return
      const { width, height } = target
      const pixel = (at: number, edge: number) => Math.max(0, Math.min(edge - 1, Math.round(at)))
      const { phase, x, y, x2, y2 } = point
      input.touch({
        phase,
        picture: { width, height },
        x: pixel(x, width),
        y: pixel(y, height),
        ...(x2 !== undefined && y2 !== undefined ? { x2: pixel(x2, width), y2: pixel(y2, height) } : {}),
      })
    },
  }
}

/** Watch while the tab is visible. On refusal or repeated breaks, switch to pictures. */
export function startVideo(
  api: Pick<DeviceApi, 'video'>,
  udid: string,
  paint: Paint,
  pictures: (locked?: string) => void,
) {
  let stream: AbortController | undefined
  let retry: ReturnType<typeof setTimeout> | undefined
  let lastBreak = -Infinity

  const connect = async () => {
    const current = new AbortController()
    stream = current
    const { signal } = current
    const fallback = (reason = '') => {
      if (signal.aborted) return
      current.abort()
      // Somebody took control or gave it back. Nothing broke, so it doesn't count as a break.
      if (reason.startsWith('again:')) {
        retry = setTimeout(connect, WANTED_MS)
        return
      }
      if (!reason.startsWith('locked:')) return pictures()
      pictures(reason.slice('locked:'.length).trim())
      lastBreak = -Infinity
      retry = setTimeout(connect, LOCKED_MS)
    }
    const answer = await api.video(udid).catch((error) => {
      fallback(errorMessage(error).replace(/^handler error: /, ''))
      return null
    })
    if (signal.aborted) {
      void answer?.picture?.cancel?.()
      return
    }
    if (!answer?.picture) return fallback()
    const draw: Paint = (source, width, height) => {
      try {
        paint(source, width, height)
      } catch {
        fallback()
      }
    }
    try {
      await play(answer.picture, draw, signal, {
        ended: (reason) => {
          const message = new TextDecoder().decode(reason)
          if (/^(locked|again):/.test(message)) fallback(message)
        },
        decoderFailed: () => fallback(),
      })
    } catch {
      // The stream broke. A decoder failure already switched to pictures.
    }
    if (signal.aborted) return
    const now = performance.now()
    if (now - lastBreak < BREAK_WINDOW_MS) return fallback()
    current.abort()
    lastBreak = now
    retry = setTimeout(connect, AGAIN_MS)
  }

  const stop = () => {
    clearTimeout(retry)
    stream?.abort()
  }
  const visibility = () => {
    stop()
    lastBreak = -Infinity
    if (!document.hidden) void connect()
  }
  document.addEventListener('visibilitychange', visibility)
  visibility()
  return () => {
    document.removeEventListener('visibilitychange', visibility)
    stop()
  }
}

export function useStageScreen(host: Host, api: DeviceApi, udid: string, watching: boolean) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const [fallback, setFallback] = useState(false)
  const [locked, setLocked] = useState<string | null>(null)
  const [size, setSize] = useState<Omit<Screen, 'src'> | null>(null)
  const [fps, setFps] = useState(0)
  const video = canPlay(api.worker) && !fallback
  const showingVideo = video && locked === null
  const pictures = useLiveScreen(host, api, showingVideo ? null : udid, watching && !showingVideo)

  useEffect(() => {
    if (!watching) {
      setFallback(false)
      setLocked(null)
      setSize(null)
      setFps(0)
      return
    }
    if (!video) return
    const target = canvas.current
    const context = target?.getContext('2d')
    if (!target || !context) {
      setFallback(true)
      return
    }
    let frames = 0
    let first = true
    const timer = window.setInterval(() => {
      setFps(frames)
      frames = 0
    }, 1000)
    const paint: Paint = (source, width, height) => {
      if (first || target.width !== width || target.height !== height) {
        first = false
        setLocked(null)
        target.width = width
        target.height = height
        setSize({ deviceWidth: width, deviceHeight: height })
      }
      context.drawImage(source, 0, 0, width, height)
      frames++
    }
    const stop = startVideo(api, udid, paint, (reason) => {
      if (reason === undefined) {
        setLocked(null)
        setFallback(true)
        return
      }
      first = true
      context.clearRect(0, 0, target.width, target.height)
      setLocked(reason)
    })
    return () => {
      stop()
      window.clearInterval(timer)
    }
  }, [api, udid, watching, video])

  return {
    canvas: video ? canvas : undefined,
    locked,
    screen: showingVideo ? size : pictures.screen,
    error: video ? null : pictures.error,
    fps: showingVideo ? fps : pictures.fps,
  }
}

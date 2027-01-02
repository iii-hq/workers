import { errorMessage } from '@iii-dev/console-ui/format'
import { type RefObject, useEffect, useState } from 'react'
import type { Bytes, RemoteApi, RemoteDevice } from './api'
import { codecOf, createSplitter, type Frame } from './frames'
import { canWebRtc, playWebRtc } from './webrtc'

export type Picture =
  | { state: 'connecting' }
  /** `stills`: this browser can't decode the video, so pictures follow each other slowly. */
  | { state: 'live' | 'stills' }
  | { state: 'gone'; why: string }

/** A decoder this far behind starts again at the next whole picture. */
const BEHIND = 8
const TRIES = 5
const AGAIN_MS = 1_000
const STILL_EVERY_MS = 1_000
/** Shown between two pictures; the decoder wants times that grow. */
const STEP_US = 16_667

class NoDecoder extends Error {}

export type Paint = (source: CanvasImageSource, width: number, height: number) => void

/** Resolves after `ms`, or as soon as `signal` ends it. */
export const wait = (ms: number, signal: AbortSignal) =>
  new Promise<void>((done) => {
    if (signal.aborted) return done()
    const end = () => {
      clearTimeout(timer)
      signal.removeEventListener('abort', end)
      done()
    }
    const timer = setTimeout(end, ms)
    signal.addEventListener('abort', end)
  })

/** Draws one stream until it ends. Resolves when the lease is over, throws when it broke off. */
export async function play(
  picture: Bytes,
  paint: Paint,
  signal: AbortSignal,
  events?: { ended: (reason: Uint8Array) => void; decoderFailed: () => void },
) {
  let decoder: VideoDecoder | null = null
  let failed: Error | null = null
  let whole = false
  let decoded = false
  let time = 0

  const configure = async (description: Uint8Array<ArrayBuffer>) => {
    const config = { codec: codecOf(description), description, optimizeForLatency: true }
    const { supported } = await VideoDecoder.isConfigSupported(config).catch(() => ({ supported: false }))
    if (!supported) throw new NoDecoder()
    decoder ??= new VideoDecoder({
      output: (frame) => {
        decoded = true
        if (!signal.aborted) paint(frame, frame.displayWidth, frame.displayHeight)
        frame.close()
      },
      error: (error) => {
        failed = error
        events?.decoderFailed()
      },
    })
    decoder.configure(config)
    whole = false
  }
  const decode = (frame: Frame) => {
    if (decoder?.state !== 'configured') return
    if (decoder.decodeQueueSize > BEHIND) whole = false
    whole ||= frame.kind === 'key'
    if (!whole) return
    decoder.decode(
      new EncodedVideoChunk({ type: frame.kind === 'key' ? 'key' : 'delta', timestamp: time, data: frame.payload }),
    )
    time += STEP_US
  }
  const seed = async (jpeg: Uint8Array<ArrayBuffer>) => {
    const still = await createImageBitmap(new Blob([jpeg], { type: 'image/jpeg' })).catch(() => null)
    if (still && !decoded && !signal.aborted) paint(still, still.width, still.height)
    still?.close()
  }

  const split = createSplitter()
  // Nobody looks any more: the pool stops sending at once.
  const leave = () => void picture.cancel?.()
  // It may have come too late.
  if (signal.aborted) return leave()
  signal.addEventListener('abort', leave)
  try {
    for await (const piece of picture) {
      if (signal.aborted) return
      if (failed) throw failed
      for (const frame of split(piece)) {
        if (frame.kind === 'ended') return events?.ended(frame.payload)
        if (frame.kind === 'seed') void seed(frame.payload)
        try {
          if (frame.kind === 'description') await configure(frame.payload)
          else if (frame.kind === 'key' || frame.kind === 'delta') decode(frame)
        } catch (error) {
          events?.decoderFailed()
          throw error
        }
      }
    }
  } finally {
    signal.removeEventListener('abort', leave)
    // `configure` made it, which the compiler can't see from here.
    const made = decoder as VideoDecoder | null
    if (made && made.state !== 'closed') made.close()
  }
  throw new Error('the picture broke off')
}

/** One picture after the other, for a browser without the decoder (a page without HTTPS has none). */
async function stills(api: RemoteApi, device: string, paint: Paint, signal: AbortSignal) {
  while (!signal.aborted) {
    const data = (await api.screenshot(device)).find((block) => block.type === 'image')?.data
    if (!data) throw new Error('the device sent no picture')
    const image = new Image()
    image.src = `data:image/jpeg;base64,${data}`
    await image.decode()
    if (!signal.aborted) paint(image, image.naturalWidth, image.naturalHeight)
    await wait(STILL_EVERY_MS, signal)
  }
}

/** Shows a device's live picture in `canvas` while its pane and the tab are seen. `again` starts it anew. */
export function usePicture(
  api: RemoteApi,
  { id: device, picture: comes }: RemoteDevice,
  canvas: RefObject<HTMLCanvasElement | null>,
  again: number,
  visible: boolean,
) {
  const [picture, setPicture] = useState<Picture>({ state: 'connecting' })
  const [size, setSize] = useState<{ width: number; height: number } | null>(null)
  const [hidden, setHidden] = useState(document.hidden)

  useEffect(() => {
    const look = () => setHidden(document.hidden)
    document.addEventListener('visibilitychange', look)
    return () => document.removeEventListener('visibilitychange', look)
  }, [])

  const seen = visible && !hidden
  useEffect(() => {
    // Also while nobody looks: a picture that stands still takes no touch.
    setPicture({ state: 'connecting' })
    if (!seen) return
    const stop = new AbortController()
    const { signal } = stop
    let tries = 0
    let painted: Picture['state'] = 'live'
    const paint: Paint = (source, width, height) => {
      const target = canvas.current
      if (!target) return
      if (target.width !== width || target.height !== height) {
        target.width = width
        target.height = height
        setSize({ width, height })
      }
      target.getContext('2d')?.drawImage(source, 0, 0, width, height)
      tries = 0
      setPicture((now) => (now.state === painted ? now : ({ state: painted } as Picture)))
    }
    const run = async () => {
      const direct = comes === 'webrtc'
      let video = direct ? canWebRtc() : 'VideoDecoder' in window
      while (!signal.aborted) {
        try {
          painted = video ? 'live' : 'stills'
          if (video && direct) await playWebRtc(api, device, paint, signal)
          else if (video) await play(await api.watch(device), paint, signal)
          else await stills(api, device, paint, signal)
          // The lease is over: the list takes the device away.
          return
        } catch (error) {
          if (signal.aborted) return
          if (error instanceof NoDecoder) {
            video = false
            continue
          }
          if (++tries >= TRIES) {
            // Some networks let no direct connection through: pictures still come.
            if (direct && video) {
              video = false
              tries = 0
              continue
            }
            return setPicture({ state: 'gone', why: errorMessage(error) })
          }
          setPicture({ state: 'connecting' })
          await wait(AGAIN_MS, signal)
        }
      }
    }
    void run()
    return () => stop.abort()
  }, [api, device, comes, canvas, seen, again])

  return { picture, size }
}

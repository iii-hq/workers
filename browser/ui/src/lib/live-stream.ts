import type { ExtensionIii } from '@iii-dev/console-ui'

/**
 * The WebRTC live view's viewer side (`live_view: webrtc` in the worker).
 *
 * The worker only signals: `browser::stream::start` returns the offer of
 * a peer connection inside the worker's Chromium, which captures the tab at
 * the compositor and sends it as hardware-encoded video. This end answers
 * (`browser::stream::answer`), plays the track in a `<video>`, and sends the
 * person's mouse, wheel and keyboard back on the connection's data
 * channels: nothing per frame or per keystroke crosses the iii bus.
 *
 * Everything here lives outside React state: frames go from the decoder to
 * the `<video>` without a render, and input goes from the DOM event to the
 * data channel. React hears only status changes.
 */

export const BROWSER_STREAM_START_FUNCTION_ID = 'browser::stream::start'
export const BROWSER_STREAM_ANSWER_FUNCTION_ID = 'browser::stream::answer'
export const BROWSER_STREAM_RENEW_FUNCTION_ID = 'browser::stream::renew'
export const BROWSER_STREAM_STOP_FUNCTION_ID = 'browser::stream::stop'

/** `connecting`: signaling or waiting for the first frame. `live`: frames
 * are on screen. `reconnecting`: the connection dropped and is coming back
 * (the last frame stays up). `unavailable`: the worker streams this tab over
 * the screencast (setting off, incognito, another engine) — fall back.
 * `failed`: it would not connect — fall back. */
export type LiveStreamStatus =
  | 'connecting'
  | 'live'
  | 'reconnecting'
  | 'unavailable'
  | 'failed'
  | 'stopped'

const LEASE_MS = 20_000
const RENEW_MS = 8_000
/** A connection that stays `disconnected` this long is rebuilt. */
const DISCONNECT_GRACE_MS = 2_500
/** Reconnects in a row before giving up to the screencast. */
const MAX_ATTEMPTS = 4
/** How long a new connection may take to show its first frame. */
const FIRST_FRAME_TIMEOUT_MS = 8_000

/** CDP modifier bits: Alt=1, Ctrl=2, Meta=4, Shift=8. */
export function modifierBits(e: {
  altKey: boolean
  ctrlKey: boolean
  metaKey: boolean
  shiftKey: boolean
}): number {
  return (e.altKey ? 1 : 0) | (e.ctrlKey ? 2 : 0) | (e.metaKey ? 4 : 0) | (e.shiftKey ? 8 : 0)
}

/** A CSS cursor from the page, if it is a plain keyword (a page's own
 * `url(...)` cursor image is not loaded into the console). */
const VIEWER_MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform)

/** The viewer's own shortcut key as a CDP modifier bit: ⌘ on a Mac, else Ctrl. */
export const VIEWER_COMMAND_BIT = VIEWER_MAC ? 4 : 2

/** A Mac viewer driving a browser on Linux or Windows: ⌘ is the shortcut
 * key at one end and Ctrl at the other, so swap the two (⌘C copies, and a
 * ⌘-click opens a new tab). Bits as `modifierBits`: ctrl 2, meta 4. */
export function remoteModifiers(modifiers: number, swap: boolean): number {
  if (!swap) return modifiers
  return (modifiers & ~6) | (modifiers & 4 ? 2 : 0) | (modifiers & 2 ? 4 : 0)
}

const META_AS_CONTROL: Record<string, { key: string; code: string; keyCode: number }> = {
  MetaLeft: { key: 'Control', code: 'ControlLeft', keyCode: 17 },
  MetaRight: { key: 'Control', code: 'ControlRight', keyCode: 17 },
  ControlLeft: { key: 'Meta', code: 'MetaLeft', keyCode: 91 },
  ControlRight: { key: 'Meta', code: 'MetaRight', keyCode: 92 },
}

export function safeCursor(cursor: unknown): string {
  return typeof cursor === 'string' && /^[a-z-]+$/.test(cursor) ? cursor : 'default'
}

export interface LiveStreamOptions {
  iii: ExtensionIii
  sessionId: string
  viewerId: string
  /** Frame pixels per CSS pixel wanted now (the screen's density). */
  scale: () => number
  onStatus: (status: LiveStreamStatus, detail?: string) => void
  /** The page's CSS cursor under the pointer changed. */
  onCursor?: (cursor: string) => void
  /** The page viewport (input coordinate space) changed. */
  onSize?: (width: number, height: number) => void
}

export interface LiveSnapshot {
  dataUrl: string
  width: number
  height: number
}

type StartResponse = {
  stream_id: string
  sdp: string
  width: number
  height: number
  frame_width: number
  frame_height: number
  input: boolean
  ice_servers?: RTCIceServer[]
}

function waitForIce(pc: RTCPeerConnection, ms: number): Promise<void> {
  if (pc.iceGatheringState === 'complete') return Promise.resolve()
  return new Promise((resolve) => {
    const timer = window.setTimeout(resolve, ms)
    pc.addEventListener('icegatheringstatechange', () => {
      if (pc.iceGatheringState === 'complete') {
        window.clearTimeout(timer)
        resolve()
      }
    })
  })
}

/** The viewer's screen in CSS px (the most its pane can grow to). */
function screenSize(): { screen_width?: number; screen_height?: number } {
  const screen = typeof window === 'undefined' ? undefined : window.screen
  if (!screen?.width || !screen?.height) return {}
  return { screen_width: Math.round(screen.width), screen_height: Math.round(screen.height) }
}

function errorText(error: unknown): string {
  if (error instanceof Error) return error.message
  if (typeof error === 'string') return error
  return JSON.stringify(error)
}

/** Streams on screen in this window, for diagnostics and benchmarks:
 * `globalThis.__iiiBrowserLiveStreams` (a Set of LiveStream). */
const registry: Set<LiveStream> = ((globalThis as Record<string, unknown>).__iiiBrowserLiveStreams ??=
  new Set<LiveStream>()) as Set<LiveStream>

/** Whether two sizes have the same shape, to within the rounding of a
 * scaled frame's even dimensions. */
function sameShape(w1: number, h1: number, w2: number, h2: number): boolean {
  return Math.abs((w1 * h2) / (h1 * w2) - 1) < 0.01
}

export class LiveStream {
  status: LiveStreamStatus = 'connecting'
  /** The page viewport in CSS px: the coordinate space input is sent in. */
  viewport = { width: 0, height: 0 }
  /** Frame pixels per CSS pixel of the page: a frame `w` pixels wide shows
   * `w / density` CSS pixels of it. */
  density = 1
  /** The host sends a fixed-size picture with the page in its top left
   * while the pane is being resized (see `beginResize`). */
  padded = false
  /** That picture's frame size and density (kept after it ends: its last
   * frames may still be on screen). */
  private padFrame: { width: number; height: number; density: number } | null = null
  /** The viewport a frame of its exact size was last shown for. */
  private exactFor: { width: number; height: number } | null = null

  /** Frame pixels per page CSS pixel of a frame this size: the padded
   * picture's own density for its frames, the stream's for the rest. A
   * frame the sender scaled down under load (WebRTC lowers the resolution,
   * keeping the shape) shows the same page, at a lower density. */
  densityOf(frameWidth: number, frameHeight: number): number {
    const pad = this.padFrame
    if (pad && frameWidth === pad.width && frameHeight === pad.height) return pad.density
    if (pad && this.padded && sameShape(frameWidth, frameHeight, pad.width, pad.height)) {
      return (pad.density * frameWidth) / pad.width
    }
    const d = this.density || 1
    const { width, height } = this.viewport
    if (width > 0 && height > 0) {
      const exact =
        Math.abs(frameWidth / d - width) <= 2 && Math.abs(frameHeight / d - height) <= 2
      if (exact) this.exactFor = this.viewport
      // A smaller frame of the same shape is a scaled-down frame of this
      // viewport only once this viewport has shown: right after a resize it
      // is the old picture, still at the stream's density.
      const settled = this.exactFor === this.viewport
      if (
        !exact &&
        settled &&
        frameWidth < width * d &&
        sameShape(frameWidth, frameHeight, width, height)
      ) {
        return frameWidth / width
      }
    }
    return d
  }
  /** False on a read-only tab: the picture streams, input is ignored. */
  input = false
  /** The page's selected text, kept current for the console's copy. */
  selection = ''
  /** Called with the page's CSS cursor under the pointer as it changes. */
  cursorListener: ((cursor: string) => void) | null = null
  /** Whether the browser end is a Mac (learnt from its first message). */
  private remoteMac: boolean | null = null

  private readonly opts: LiveStreamOptions
  private pc: RTCPeerConnection | null = null
  private control: RTCDataChannel | null = null
  private hover: RTCDataChannel | null = null
  private track: MediaStreamTrack | null = null
  private video: HTMLVideoElement | null = null
  private generation = 0
  private attempts = 0
  private renewTimer: number | undefined
  private disconnectTimer: number | undefined
  private firstFrameTimer: number | undefined
  private stopped = false
  private frameCallback: number | undefined

  constructor(opts: LiveStreamOptions) {
    this.opts = opts
    registry.add(this)
  }

  /** Receive-side numbers of the current connection (diagnostics). */
  async stats(): Promise<Record<string, unknown> | null> {
    const pc = this.pc
    if (!pc) return null
    let out: Record<string, unknown> | null = null
    ;(await pc.getStats()).forEach((entry) => {
      if (entry.type === 'inbound-rtp' && entry.kind === 'video') {
        out = {
          width: entry.frameWidth,
          height: entry.frameHeight,
          fps: entry.framesPerSecond,
          frames_decoded: entry.framesDecoded,
          frames_dropped: entry.framesDropped,
          bytes_received: entry.bytesReceived,
          jitter_buffer_ms:
            entry.jitterBufferEmittedCount > 0
              ? (1000 * entry.jitterBufferDelay) / entry.jitterBufferEmittedCount
              : null,
          decoder: entry.decoderImplementation,
          codec: entry.codecId,
        }
      }
    })
    return out
  }

  /** Open the stream (or open it again). */
  async start(): Promise<void> {
    const generation = ++this.generation
    this.closePeer()
    const { iii, sessionId, viewerId } = this.opts
    let offer: StartResponse
    try {
      offer = (await iii.call(BROWSER_STREAM_START_FUNCTION_ID, {
        session_id: sessionId,
        viewer_id: viewerId,
        scale: this.opts.scale(),
        lease_ms: LEASE_MS,
        ...screenSize(),
      })) as StartResponse
    } catch (error) {
      if (generation !== this.generation || this.stopped) return
      const text = errorText(error)
      // The worker refusing is final (setting, incognito, engine); anything
      // else is worth another try.
      if (/live view unavailable/i.test(text)) this.setStatus('unavailable', text)
      else this.retry(text)
      return
    }
    if (generation !== this.generation || this.stopped) return
    this.viewport = { width: offer.width, height: offer.height }
    if (offer.width > 0 && offer.frame_width > 0) this.density = offer.frame_width / offer.width
    this.input = offer.input
    this.opts.onSize?.(offer.width, offer.height)

    const pc = new RTCPeerConnection({
      iceServers: offer.ice_servers ?? [],
      bundlePolicy: 'max-bundle',
    })
    this.pc = pc
    pc.ontrack = (event) => {
      const receiver = event.receiver as RTCRtpReceiver & {
        jitterBufferTarget?: number | null
        playoutDelayHint?: number | null
      }
      // Render each frame as soon as it decodes: no jitter buffer beyond
      // what reassembly needs, no smoothing delay. A late frame is shown
      // late, never queued behind a buffer.
      try {
        receiver.jitterBufferTarget = 0
      } catch {}
      try {
        receiver.playoutDelayHint = 0
      } catch {}
      const track = event.track
      this.track = track
      // A reconnect keeps the old frame up until the new track has media,
      // so the pane never blanks between the two connections.
      if (this.video?.srcObject && track.muted) {
        track.addEventListener(
          'unmute',
          () => {
            if (this.track === track) this.bindVideo()
          },
          { once: true },
        )
      } else {
        this.bindVideo()
      }
    }
    pc.ondatachannel = (event) => {
      const channel = event.channel
      if (channel.label === 'input') {
        this.control = channel
        channel.onmessage = (message) => this.onControl(message.data)
      } else if (channel.label === 'hover') {
        this.hover = channel
      }
    }
    pc.onconnectionstatechange = () => {
      if (generation !== this.generation) return
      const state = pc.connectionState
      window.clearTimeout(this.disconnectTimer)
      if (state === 'failed') this.retry('connection failed')
      else if (state === 'disconnected') {
        this.disconnectTimer = window.setTimeout(() => {
          if (generation === this.generation && pc.connectionState !== 'connected') {
            this.retry('connection lost')
          }
        }, DISCONNECT_GRACE_MS)
      }
    }
    try {
      await pc.setRemoteDescription({ type: 'offer', sdp: offer.sdp })
      await pc.setLocalDescription(await pc.createAnswer())
      await waitForIce(pc, 1_500)
      if (generation !== this.generation || this.stopped) return
      await iii.call(BROWSER_STREAM_ANSWER_FUNCTION_ID, {
        session_id: sessionId,
        viewer_id: viewerId,
        sdp: pc.localDescription?.sdp ?? '',
      })
    } catch (error) {
      if (generation === this.generation && !this.stopped) this.retry(errorText(error))
      return
    }
    this.armRenew(generation)
    window.clearTimeout(this.firstFrameTimer)
    this.firstFrameTimer = window.setTimeout(() => {
      if (generation === this.generation && this.status !== 'live') {
        this.retry('no frame arrived')
      }
    }, FIRST_FRAME_TIMEOUT_MS)
  }

  /** Resolves true once the `<video>` shows a frame of this CSS size (the
   * page after a resize), false after `timeoutMs` without one. */
  frameShown(width: number, height: number, timeoutMs: number): Promise<boolean> {
    const video = this.video
    if (!video || typeof video.requestVideoFrameCallback !== 'function') {
      return new Promise((resolve) => window.setTimeout(() => resolve(false), Math.min(timeoutMs, 100)))
    }
    // A padded picture holds every size: the next frame carries the page as
    // it is.
    const padded = this.padded
    return new Promise((resolve) => {
      let handle: number | undefined
      const finish = (shown: boolean) => {
        window.clearTimeout(timer)
        if (handle !== undefined) video.cancelVideoFrameCallback?.(handle)
        resolve(shown)
      }
      const timer = window.setTimeout(() => {
        handle = undefined
        finish(false)
      }, timeoutMs)
      const check = (_now: number, frame: VideoFrameCallbackMetadata) => {
        handle = undefined
        const d = this.densityOf(frame.width, frame.height)
        if (
          padded ||
          (Math.abs(frame.width / d - width) <= 2 && Math.abs(frame.height / d - height) <= 2)
        ) {
          finish(true)
        } else {
          handle = video.requestVideoFrameCallback(check)
        }
      }
      handle = video.requestVideoFrameCallback(check)
    })
  }

  /** Show the stream in this `<video>` (null: detach). The element keeps
   * its last frame through a reconnect, so a dropped connection never
   * flashes black. */
  attach(video: HTMLVideoElement | null): void {
    if (this.video === video) return
    if (this.video && this.frameCallback !== undefined) {
      this.video.cancelVideoFrameCallback?.(this.frameCallback)
    }
    this.video = video
    this.bindVideo()
  }

  private bindVideo(): void {
    const video = this.video
    const track = this.track
    if (!video || !track) return
    const current = video.srcObject as MediaStream | null
    if (current?.getVideoTracks()[0] !== track) {
      video.srcObject = new MediaStream([track])
    }
    video.muted = true
    video.playsInline = true
    void video.play().catch(() => {})
    const generation = this.generation
    const onFrame = () => {
      if (generation !== this.generation) return
      this.frameCallback = undefined
      this.attempts = 0
      window.clearTimeout(this.firstFrameTimer)
      if (this.status !== 'live') this.setStatus('live')
    }
    if (typeof video.requestVideoFrameCallback === 'function') {
      this.frameCallback = video.requestVideoFrameCallback(onFrame)
    } else {
      video.addEventListener('playing', onFrame, { once: true })
    }
  }

  private onControl(data: unknown): void {
    if (typeof data !== 'string') return
    let message: Record<string, unknown>
    try {
      message = JSON.parse(data)
    } catch {
      return
    }
    switch (message.t) {
      case 'size': {
        const width = Number(message.w)
        const height = Number(message.h)
        if (width > 0 && height > 0) {
          this.viewport = { width, height }
          this.opts.onSize?.(width, height)
        }
        const density = Number(message.d)
        if (density > 0) this.density = density
        const pad = message.pad as { w?: unknown; h?: unknown; d?: unknown } | false | undefined
        if (pad === false) this.padded = false
        else if (pad && Number(pad.w) > 0 && Number(pad.h) > 0 && Number(pad.d) > 0) {
          this.padded = true
          this.padFrame = { width: Number(pad.w), height: Number(pad.h), density: Number(pad.d) }
        }
        if (typeof message.input === 'boolean') this.input = message.input
        if (typeof message.mac === 'boolean') this.remoteMac = message.mac
        return
      }
      case 'cursor': {
        const cursor = safeCursor(message.cursor)
        this.cursorListener?.(cursor)
        this.opts.onCursor?.(cursor)
        return
      }
      case 'selection':
        this.selection = typeof message.text === 'string' ? message.text : ''
        return
      default:
    }
  }

  private armRenew(generation: number): void {
    window.clearInterval(this.renewTimer)
    this.renewTimer = window.setInterval(() => {
      if (generation !== this.generation || this.stopped) return
      void this.opts.iii
        .call(BROWSER_STREAM_RENEW_FUNCTION_ID, {
          session_id: this.opts.sessionId,
          viewer_id: this.opts.viewerId,
          scale: this.opts.scale(),
          lease_ms: LEASE_MS,
        })
        .then((out) => {
          if (generation !== this.generation || this.stopped) return
          if ((out as { alive?: boolean } | null)?.alive === false) this.retry('stream ended')
        })
        .catch(() => {})
    }, RENEW_MS)
  }

  private retry(reason: string): void {
    if (this.stopped) return
    this.attempts++
    if (this.attempts > MAX_ATTEMPTS) {
      this.setStatus('failed', reason)
      this.closePeer()
      return
    }
    this.setStatus(this.status === 'live' || this.status === 'reconnecting' ? 'reconnecting' : 'connecting', reason)
    const delay = Math.min(2_000, 150 * 2 ** (this.attempts - 1))
    const generation = ++this.generation
    window.setTimeout(() => {
      if (generation === this.generation && !this.stopped) void this.start()
    }, delay)
  }

  private setStatus(status: LiveStreamStatus, detail?: string): void {
    this.status = status
    this.opts.onStatus(status, detail)
  }

  // -------------------------------------------------------------------------
  // Input

  /** The pane is being resized: the host switches to a fixed-size
   * picture, so the page reflows live without a new encoder session per
   * size, and switches back on its own once the resizing stops. */
  beginResize(): void {
    const channel = this.control
    if (channel?.readyState === 'open') channel.send(JSON.stringify({ t: 'pad' }))
  }

  private send(message: object, lossy = false): void {
    if (!this.input) return
    const channel = lossy && this.hover?.readyState === 'open' ? this.hover : this.control
    if (channel?.readyState === 'open') channel.send(JSON.stringify(message))
  }

  /** Pointer moved to a page point (`buttons`: held buttons, DOM bits). */
  private get swapCommand(): boolean {
    return VIEWER_MAC && this.remoteMac === false
  }

  move(x: number, y: number, buttons: number, modifiers: number): void {
    modifiers = remoteModifiers(modifiers, this.swapCommand)
    // A hover may be lost or overtaken; a drag's moves keep their order.
    this.send({ t: 'm', x, y, b: buttons, m: modifiers }, buttons === 0)
  }

  /** A button went down or up (`button`: DOM button index). */
  press(
    down: boolean,
    x: number,
    y: number,
    button: number,
    buttons: number,
    clickCount: number,
    modifiers: number,
  ): void {
    modifiers = remoteModifiers(modifiers, this.swapCommand)
    this.send({ t: down ? 'd' : 'u', x, y, button, b: buttons, c: Math.max(1, clickCount), m: modifiers })
  }

  wheel(x: number, y: number, dx: number, dy: number, modifiers: number): void {
    this.send({ t: 'w', x, y, dx, dy, m: remoteModifiers(modifiers, this.swapCommand) })
  }

  key(
    down: boolean,
    e: { key: string; code: string; keyCode: number; location: number; repeat: boolean },
    modifiers: number,
    text?: string,
  ): void {
    const swap = this.swapCommand
    const as = swap ? META_AS_CONTROL[e.code] : undefined
    if (swap) modifiers = remoteModifiers(modifiers, true)
    this.send({
      t: 'k',
      type: down ? 'down' : 'up',
      key: as?.key ?? e.key,
      code: as?.code ?? e.code,
      kc: as?.keyCode ?? e.keyCode,
      loc: e.location,
      rep: e.repeat,
      m: modifiers,
      ...(text ? { text } : {}),
    })
  }

  /** Insert text at the page's caret (paste, composed input). */
  text(text: string): void {
    if (text) this.send({ t: 'i', text })
  }

  /** The frame on screen, as a still (annotate mode freezes on it). */
  snapshot(): LiveSnapshot | null {
    const video = this.video
    if (!video || video.videoWidth <= 0 || video.videoHeight <= 0) return null
    const canvas = document.createElement('canvas')
    canvas.width = video.videoWidth
    canvas.height = video.videoHeight
    const context = canvas.getContext('2d')
    if (!context) return null
    context.drawImage(video, 0, 0)
    return {
      dataUrl: canvas.toDataURL('image/png'),
      width: this.viewport.width,
      height: this.viewport.height,
    }
  }

  private closePeer(): void {
    window.clearInterval(this.renewTimer)
    window.clearTimeout(this.disconnectTimer)
    window.clearTimeout(this.firstFrameTimer)
    this.control = null
    this.hover = null
    if (this.pc) {
      try {
        this.pc.close()
      } catch {}
      this.pc = null
    }
  }

  /** End the stream for good (unmount, tab switch). */
  stop(): void {
    if (this.stopped) return
    this.stopped = true
    registry.delete(this)
    this.generation++
    this.closePeer()
    this.track = null
    this.status = 'stopped'
    void this.opts.iii
      .call(BROWSER_STREAM_STOP_FUNCTION_ID, {
        session_id: this.opts.sessionId,
        viewer_id: this.opts.viewerId,
      })
      .catch(() => {})
  }
}

import type { RemoteApi } from './api'

/* A cloud simulator sends its picture straight to the browser. After T3 Code's
   packages/client-runtime/src/device/stream.ts, MIT, Copyright (c) 2026 T3
   Tools Inc. */

type Paint = (source: CanvasImageSource, width: number, height: number) => void

const CHECK_MS = 5_000
/** Without a new frame for so long the connection is made again. */
const STALLED_MS = 15_000
/** The offer carries every way to reach this browser: none can be added later. */
const GATHER_MS = 4_000

/** The other side wants a version 4 UUID, which `crypto.randomUUID` gives on HTTPS only. */
function sessionId(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 0x0f) | 0x40
  bytes[8] = (bytes[8] & 0x3f) | 0x80
  const hex = Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')
  return hex.replace(/^(.{8})(.{4})(.{4})(.{4})(.{12})$/, '$1-$2-$3-$4-$5')
}

function gathered(connection: RTCPeerConnection): Promise<void> {
  return new Promise((done) => {
    const finish = () => {
      window.clearTimeout(timer)
      connection.removeEventListener('icegatheringstatechange', look)
      done()
    }
    const look = () => connection.iceGatheringState === 'complete' && finish()
    const timer = window.setTimeout(finish, GATHER_MS)
    connection.addEventListener('icegatheringstatechange', look)
    look()
  })
}

export const canWebRtc = () => typeof RTCPeerConnection !== 'undefined'

/** Draws the picture until `signal` ends it. Throws when it broke off or never came. */
export async function playWebRtc(api: RemoteApi, device: string, paint: Paint, signal: AbortSignal): Promise<void> {
  const settings = await api.rtcSettings(device)
  if (signal.aborted) return
  const session = sessionId()
  const connection = new RTCPeerConnection({
    iceServers: settings.ice_servers,
    iceTransportPolicy: settings.ice_transport_policy,
  })
  // Only a video in the document tells of its frames; it stays unseen.
  const video = document.createElement('video')
  video.muted = true
  video.playsInline = true
  video.setAttribute('aria-hidden', 'true')
  video.style.cssText = 'position:fixed;width:1px;height:1px;opacity:0;pointer-events:none;left:0;top:0'
  document.body.append(video)

  let last = performance.now()
  let timer = 0
  let over = false
  let leave = () => {}
  // It lets go of the screen there; the page may be closing already.
  const closeThere = () => void api.rtcClose(device, session).catch(() => {})
  try {
    await new Promise<void>((done, fail) => {
      leave = () => done()
      signal.addEventListener('abort', leave)
      const present = () => {
        if (signal.aborted) return
        last = performance.now()
        if (video.videoWidth > 0) paint(video, video.videoWidth, video.videoHeight)
        video.requestVideoFrameCallback(present)
      }
      timer = window.setInterval(() => {
        if (performance.now() - last >= STALLED_MS) fail(new Error('the picture stopped'))
      }, CHECK_MS)
      connection.ontrack = (event) => {
        video.srcObject = event.streams[0] ?? new MediaStream([event.track])
        void video.play().catch(() => {})
        video.requestVideoFrameCallback(present)
      }
      connection.onconnectionstatechange = () => {
        if (connection.connectionState === 'failed') fail(new Error('the connection to the picture failed'))
      }
      const connect = async () => {
        const line = connection.addTransceiver('video', { direction: 'recvonly' })
        const codecs = RTCRtpReceiver.getCapabilities('video')?.codecs ?? []
        const h264 = (codec: { mimeType: string }) => codec.mimeType.toLowerCase() === 'video/h264'
        if (codecs.length > 0) {
          line.setCodecPreferences([...codecs.filter(h264), ...codecs.filter((codec) => !h264(codec))])
        }
        await connection.setLocalDescription(await connection.createOffer())
        await gathered(connection)
        const offer = connection.localDescription?.sdp
        if (signal.aborted || !offer) return
        const answer = await api.rtcOffer(device, session, offer)
        // It was closed there before it was open: once more.
        if (over) return closeThere()
        if (!signal.aborted) await connection.setRemoteDescription({ type: 'answer', sdp: answer })
      }
      connect().catch(fail)
    })
  } finally {
    over = true
    signal.removeEventListener('abort', leave)
    window.clearInterval(timer)
    connection.close()
    video.srcObject = null
    video.remove()
    closeThere()
  }
}

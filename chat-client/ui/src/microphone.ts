/** The microphone of this device, as a stream of sound at the rate that the Voice worker takes. */

import { Lift, Resampler } from './pcm'

export interface Microphone {
  /** Gives the last of the sound, and lets the microphone go. */
  stop(): Promise<void>
}

export type OpenMicrophone = (
  onSound: (sound: Float32Array) => void,
  /** It is gone while it was used: taken out, or taken by a call. */
  onGone: () => void,
) => Promise<Microphone>

/** Why no page at this address gets a microphone, or null. It is not asked for: the browser only gives none. */
export const noMicrophone = (): string | null =>
  window.isSecureContext !== false && typeof navigator.mediaDevices?.getUserMedia === 'function'
    ? null
    : 'The browser gives a microphone only to a page with a secure address. Open the ADE with https, or on its own machine as localhost.'

class NoMicrophone extends Error {}

/** What went wrong, and what the person can do. */
export function whyNoMicrophone(error: unknown): string {
  if (error instanceof NoMicrophone) return error.message
  switch ((error as Error | null)?.name) {
    case 'NotAllowedError':
    case 'SecurityError':
      return 'This page may not use the microphone. Allow it in the settings of your browser for this address, and in those of your system for the browser. Then press again.'
    case 'NotFoundError':
    case 'OverconstrainedError':
      return 'No microphone was found. Connect one, and press again.'
    case 'NotReadableError':
    case 'AbortError':
      return 'The microphone did not start. Another program may be using it.'
    default:
      return 'The microphone did not start. Press again.'
  }
}

/**
 * It runs beside the page, so that a busy page loses no sound. The page can load no file of its own: it is made here.
 * As long as it is asked for it gives what it has, in pieces of about a twentieth of a second.
 */
const WORKLET = `
class ChatClientMicrophone extends AudioWorkletProcessor {
  constructor() {
    super()
    this.all = new Float32Array(2048)
    this.at = 0
    this.port.onmessage = () => { this.give(); this.port.postMessage(null) }
  }
  give() {
    if (this.at > 0) this.port.postMessage(this.all.slice(0, this.at))
    this.at = 0
  }
  process([input]) {
    const sound = input[0]
    if (sound) {
      if (this.at + sound.length > this.all.length) this.give()
      this.all.set(sound, this.at)
      this.at += sound.length
    }
    return true
  }
}
registerProcessor('chat-client-microphone', ChatClientMicrophone)`

/** The worklet answers at once, or never. */
const LAST = 400

export const openMicrophone: OpenMicrophone = async (onSound, onGone) => {
  const why = noMicrophone()
  if (why) throw new NoMicrophone(why)
  // Before anything is waited for: what is made after that is not of the press any more, and stays silent on an iPhone.
  const context = new AudioContext()
  let stream: MediaStream | null = null
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    })
    if (context.state === 'suspended') await context.resume()
    return await listen(context, stream, onSound, onGone)
  } catch (error) {
    for (const track of stream?.getTracks() ?? []) track.stop()
    void context.close().catch(() => {})
    throw error
  }
}

async function listen(
  context: AudioContext,
  stream: MediaStream,
  onSound: (sound: Float32Array) => void,
  onGone: () => void,
): Promise<Microphone> {
  const rate = new Resampler(context.sampleRate)
  const lift = new Lift()
  const take = (sound: Float32Array) => onSound(lift.push(rate.push(sound)))
  const source = context.createMediaStreamSource(stream)
  let last = () => Promise.resolve()
  if (context.audioWorklet) {
    const url = URL.createObjectURL(new Blob([WORKLET], { type: 'text/javascript' }))
    try {
      await context.audioWorklet.addModule(url)
    } finally {
      URL.revokeObjectURL(url)
    }
    const node = new AudioWorkletNode(context, 'chat-client-microphone', { numberOfOutputs: 0 })
    let done = () => {}
    node.port.onmessage = ({ data }: MessageEvent<Float32Array | null>) => (data ? take(data) : done())
    last = () =>
      new Promise((resolve) => {
        done = resolve
        node.port.postMessage(null)
        setTimeout(resolve, LAST)
      })
    source.connect(node)
  } else {
    // An older browser: the page itself takes it.
    const node = context.createScriptProcessor(2048, 1, 1)
    node.onaudioprocess = (e) => take(e.inputBuffer.getChannelData(0).slice())
    source.connect(node)
    // Without a way out it is not asked for sound. What goes out is silence.
    node.connect(context.destination)
  }
  let open = true
  const gone = () => open && onGone()
  const [track] = stream.getAudioTracks()
  track?.addEventListener('ended', gone)
  // A phone gives the sound to a call, and does not give it back.
  context.addEventListener('statechange', () => context.state !== 'running' && gone())
  return {
    async stop() {
      if (!open) return
      open = false
      if (context.state === 'running') await last()
      onSound(lift.push(rate.end()))
      for (const track of stream.getTracks()) track.stop()
      source.disconnect()
      await context.close().catch(() => {})
    },
  }
}

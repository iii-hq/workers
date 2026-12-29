/**
 * A recording as the `voice` worker takes it. It reads WAV; a phone records
 * M4A, and chat apps send OGG. The browser can play those, so it reads them
 * here, and what leaves the page is a 16 kHz mono WAV. A WAV that is small
 * enough goes as it is.
 */

const RATE = 16_000
const HEADER_BYTES = 44

/** Plain samples (1), floats (3), or either with a longer header (0xfffe). */
const READ_BY_THE_WORKER = [1, 3, 0xfffe]

function tagAt(bytes: Uint8Array, at: number): string {
  return String.fromCharCode(...bytes.subarray(at, at + 4))
}

/** Whether the bytes are a WAV that the worker reads, whatever the file is called. */
export function isPlainWav(bytes: Uint8Array): boolean {
  if (
    bytes.length < HEADER_BYTES ||
    tagAt(bytes, 0) !== 'RIFF' ||
    tagAt(bytes, 8) !== 'WAVE'
  ) {
    return false
  }
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let at = 12
  while (at + 10 <= bytes.length && tagAt(bytes, at) !== 'fmt ') {
    const length = view.getUint32(at + 4, true)
    at += 8 + length + (length % 2)
  }
  return (
    at + 10 <= bytes.length &&
    READ_BY_THE_WORKER.includes(view.getUint16(at + 8, true))
  )
}

/** The mean of all channels at 16 kHz, as a WAV: a voice may be on one channel only. */
function wavOf(sound: AudioBuffer): Uint8Array<ArrayBuffer> {
  const length = Math.floor(sound.duration * RATE)
  const step = sound.sampleRate / RATE
  const bytes = new Uint8Array(HEADER_BYTES + length * 2)
  const view = new DataView(bytes.buffer)
  const text = (at: number, value: string) => {
    for (let i = 0; i < value.length; i++) bytes[at + i] = value.charCodeAt(i)
  }
  text(0, 'RIFF')
  view.setUint32(4, bytes.length - 8, true)
  text(8, 'WAVEfmt ')
  view.setUint32(16, 16, true) // length of the format block
  view.setUint16(20, 1, true) // plain samples
  view.setUint16(22, 1, true) // one channel
  view.setUint32(24, RATE, true)
  view.setUint32(28, RATE * 2, true) // bytes a second
  view.setUint16(32, 2, true) // bytes a sample
  view.setUint16(34, 16, true) // bits a sample
  text(36, 'data')
  view.setUint32(40, length * 2, true)
  const channels = Array.from({ length: sound.numberOfChannels }, (_, i) =>
    sound.getChannelData(i),
  )
  for (let i = 0; i < length; i++) {
    // The decoder already gives 16 kHz; a browser that kept the file's own rate
    // still gets the right speed.
    const at = Math.min(sound.length - 1, Math.round(i * step))
    let sum = 0
    for (const channel of channels) sum += channel[at]
    const sample = Math.max(-1, Math.min(1, sum / channels.length))
    view.setInt16(HEADER_BYTES + i * 2, Math.round(sample * 0x7fff), true)
  }
  return bytes
}

/**
 * `file` as a WAV of at most `maxBytes`. Rejects with the reason, as the end of
 * a sentence, when the browser finds no sound in it or it is longer than that.
 */
export async function toWav(
  file: File,
  maxBytes: number,
  secondsOf: (file: File) => Promise<number> = saidLength,
): Promise<Uint8Array<ArrayBuffer>> {
  const most = (maxBytes - HEADER_BYTES) / 2 / RATE
  const refuse = (seconds: number) => {
    if (seconds <= most) return
    throw new Error(
      `longer than the ${Math.floor(most / 60)} minutes that can be written down at once: send it in shorter parts`,
    )
  }
  const bytes = new Uint8Array(await file.arrayBuffer())
  if (bytes.length <= maxBytes && isPlainWav(bytes)) return bytes
  // Before the decoding: hours of sound would fill the memory of the tab.
  refuse(await secondsOf(file))
  let sound: AudioBuffer
  try {
    // An offline context plays nothing, asks for nothing, and resamples what it
    // decodes to its own rate.
    const context = new OfflineAudioContext(1, 1, RATE)
    sound = await context.decodeAudioData(bytes.buffer)
  } catch {
    throw new Error('this browser finds no sound it can read in it')
  }
  refuse(sound.duration)
  return wavOf(sound)
}

/** The seconds that a file says it has, 0 when it doesn't say within 3 seconds. */
function saidLength(file: File): Promise<number> {
  if (typeof Audio === 'undefined') return Promise.resolve(0)
  const url = URL.createObjectURL(file)
  const audio = new Audio()
  audio.preload = 'metadata'
  return new Promise<number>((resolve) => {
    const timer = setTimeout(() => resolve(0), 3000)
    const done = (seconds: number) => {
      clearTimeout(timer)
      // A recording straight from a recorder may say that it never ends.
      resolve(Number.isFinite(seconds) ? seconds : 0)
    }
    audio.onloadedmetadata = () => done(audio.duration)
    audio.onerror = () => done(0)
    audio.src = url
  }).finally(() => {
    audio.removeAttribute('src')
    URL.revokeObjectURL(url)
  })
}

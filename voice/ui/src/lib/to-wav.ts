/**
 * A sound file as the worker takes it. `voice::transcribe` reads WAV; a phone
 * records M4A, and a chat app sends OGG. The browser can play those, so it
 * reads them here, and what leaves the page is a 16 kHz mono WAV. A WAV goes
 * as it is.
 */

import { resampleTo16kMonoInt16 } from './capture'

const RATE = 16000
const HEADER_BYTES = 44
/** What is left to do with a file that is too much for the browser. */
export const PATH_INSTEAD = "Put a WAV of it on the worker's machine and enter its path."

/** What the file dialog offers. A dropped file is judged by what is in it. */
export const ACCEPTED = 'audio/*,.wav,.m4a,.mp3,.ogg,.opus,.webm,.flac,.aac'

/** Whether the bytes are a WAV that the worker reads, whatever the file is
    called: plain samples (1), floats (3), or either with a longer header. */
export function isWav(bytes: Uint8Array): boolean {
  const tag = (at: number) => String.fromCharCode(...bytes.subarray(at, at + 4))
  if (bytes.length < HEADER_BYTES || tag(0) !== 'RIFF' || tag(8) !== 'WAVE') return false
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  let at = 12
  while (at + 10 <= bytes.length && tag(at) !== 'fmt ') {
    const length = view.getUint32(at + 4, true)
    at += 8 + length + (length % 2)
  }
  return at + 10 <= bytes.length && [1, 3, 0xfffe].includes(view.getUint16(at + 8, true))
}

/** 16-bit mono samples at 16 kHz as a WAV file. */
export function wavOf(samples: Int16Array): Uint8Array<ArrayBuffer> {
  const bytes = new Uint8Array(HEADER_BYTES + samples.length * 2)
  const view = new DataView(bytes.buffer)
  const text = (at: number, value: string) => {
    for (let i = 0; i < value.length; i++) bytes[at + i] = value.charCodeAt(i)
  }
  text(0, 'RIFF')
  view.setUint32(4, bytes.length - 8, true)
  text(8, 'WAVEfmt ')
  view.setUint32(16, 16, true) // length of the format block
  view.setUint16(20, 1, true) // PCM
  view.setUint16(22, 1, true) // mono
  view.setUint32(24, RATE, true)
  view.setUint32(28, RATE * 2, true) // bytes a second
  view.setUint16(32, 2, true) // bytes a sample
  view.setUint16(34, 16, true) // bits a sample
  text(36, 'data')
  view.setUint32(40, samples.length * 2, true)
  for (let i = 0; i < samples.length; i++) view.setInt16(HEADER_BYTES + i * 2, samples[i], true)
  return bytes
}

/** The mean of all channels: a voice may be on one of them only. */
function mono(sound: AudioBuffer): Float32Array {
  const first = sound.getChannelData(0)
  if (sound.numberOfChannels === 1) return first
  const mixed = new Float32Array(first.length)
  for (let channel = 0; channel < sound.numberOfChannels; channel++) {
    const samples = sound.getChannelData(channel)
    for (let i = 0; i < mixed.length; i++) mixed[i] += samples[i] / sound.numberOfChannels
  }
  return mixed
}

/** `file` as a WAV of at most `maxBytes`. Rejects with a sentence for the
    person when it can't be read or is longer. */
export async function toWav(file: File, maxBytes: number): Promise<Uint8Array<ArrayBuffer>> {
  const bytes = new Uint8Array(await file.arrayBuffer())
  if (isWav(bytes)) return bytes
  let sound: AudioBuffer
  try {
    // An offline context plays nothing, asks for nothing, and resamples what
    // it decodes to its own rate.
    sound = await new OfflineAudioContext(1, 1, RATE).decodeAudioData(bytes.buffer)
  } catch {
    throw new Error(`This browser can't read the sound in ${file.name}. Save it as WAV, M4A or MP3 and try again.`)
  }
  const most = (maxBytes - HEADER_BYTES) / 2 / RATE
  if (sound.duration > most) {
    const minutes = (secs: number) => (secs / 60).toFixed(1)
    const long = `${file.name} has ${minutes(sound.duration)} minutes; up to ${minutes(most)} go from the browser.`
    throw new Error(`${long} ${PATH_INSTEAD}`)
  }
  return wavOf(resampleTo16kMonoInt16(mono(sound), sound.sampleRate))
}

/**
 * Microphone capture: opens a mono `getUserMedia` stream and turns it into
 * ~100ms batches of 16kHz mono PCM16 (`CaptureChunk`), delivered to the
 * caller's `onChunk`. Prefers an `AudioWorklet` — its processor source is
 * generated at runtime from `resampleTo16kMonoInt16.toString()` and loaded
 * from a `Blob` URL, so no extra worklet asset ships — and falls back to a
 * `ScriptProcessorNode` when `AudioWorklet` is unavailable. Wire encoding
 * (base64) and the `voice::dictation::push` calls are the caller's job
 * (see dictation.ts); this module knows nothing about the worker's wire
 * protocol, which keeps it host-independent and easy to unit test.
 */

import { type MicSilence, watchMicrophone } from './mic-watch'

const WORKLET_NAME = 'voice-capture-processor'
const BATCH_MS = 100

/**
 * Pure PCM conversion: linearly resample `input` (at `inputSampleRate`) to
 * 16kHz mono and quantize to signed 16-bit integers, clamped to
 * [-1, 1] first. Exported for direct unit testing and reused verbatim
 * inside the AudioWorklet via `.toString()` — it must stay self-contained
 * (no closures over outer variables) for that to work.
 */
export function resampleTo16kMonoInt16(input: Float32Array, inputSampleRate: number): Int16Array {
  const outputSampleRate = 16000
  const toInt16 = (sample: number): number => {
    const clamped = Math.max(-1, Math.min(1, sample))
    return clamped < 0 ? clamped * 0x8000 : clamped * 0x7fff
  }
  if (inputSampleRate === outputSampleRate) {
    const out = new Int16Array(input.length)
    for (let i = 0; i < input.length; i++) out[i] = toInt16(input[i])
    return out
  }
  const ratio = inputSampleRate / outputSampleRate
  const outputLength = Math.floor(input.length / ratio)
  const out = new Int16Array(outputLength)
  for (let i = 0; i < outputLength; i++) {
    const srcIndex = i * ratio
    const lo = Math.floor(srcIndex)
    const hi = Math.min(lo + 1, input.length - 1)
    const frac = srcIndex - lo
    out[i] = toInt16(input[lo] + (input[hi] - input[lo]) * frac)
  }
  return out
}

/**
 * Adaptive gain for quiet speakers: the streaming recognizer hears little in
 * speech that peaks 30 dB down, so a soft voice, or a laptop mic across the
 * desk, came out as no words at all. Each ~100 ms batch is lifted toward a
 * speech level of about -20 dBFS, at most 8x (+18 dB). Gain drops at once
 * when the voice gets louder, so nothing clips, and rises slowly, so a pause
 * does not pump the room noise up. Batches at the noise floor never raise
 * it. The step from the last batch's gain to this one is ramped across the
 * batch, so the change never clicks. `state.gain` carries between calls.
 *
 * Exported for unit tests and reused verbatim inside the AudioWorklet via
 * `.toString()`: it must stay self-contained (no outer variables).
 */
export function applyAutoGain(input: Float32Array, state: { gain: number }): Float32Array {
  const TARGET_RMS = 0.1
  const MAX_GAIN = 8
  const NOISE_FLOOR_RMS = 0.004
  const RISE = 0.25
  const n = input.length
  if (n === 0) return input
  let sum = 0
  let peak = 0
  for (let i = 0; i < n; i++) {
    const v = input[i]
    sum += v * v
    const a = v < 0 ? -v : v
    if (a > peak) peak = a
  }
  const rms = Math.sqrt(sum / n)
  const from = state.gain > 0 ? state.gain : 1
  let want = from
  if (rms > NOISE_FLOOR_RMS) {
    // Never push the batch's own peak past 0.95.
    const ceiling = peak > 0 ? 0.95 / peak : MAX_GAIN
    want = Math.max(1, Math.min(MAX_GAIN, TARGET_RMS / rms, ceiling))
  }
  const to = want < from ? want : from + (want - from) * RISE
  state.gain = to
  if (from === 1 && to === 1) return input
  const out = new Float32Array(n)
  for (let i = 0; i < n; i++) {
    const g = from + ((to - from) * i) / n
    const y = input[i] * g
    // Soft knee above 0.9: a peak the ramp lets through bends, not clips.
    const a = y < 0 ? -y : y
    out[i] = a <= 0.9 ? y : (y < 0 ? -1 : 1) * (0.9 + 0.1 * Math.tanh((a - 0.9) / 0.1))
  }
  return out
}

function buildWorkletModuleSource(): string {
  return [
    `const resampleTo16kMonoInt16 = ${resampleTo16kMonoInt16.toString()}`,
    `const applyAutoGain = ${applyAutoGain.toString()}`,
    '',
    'class VoiceCaptureProcessor extends AudioWorkletProcessor {',
    '  constructor() {',
    '    super()',
    '    this._chunks = []',
    '    this._bufferedSamples = 0',
    '    this._gain = { gain: 1 }',
    `    this._batchSamples = Math.ceil((sampleRate * ${BATCH_MS}) / 1000)`,
    '    this.port.onmessage = (event) => {',
    '      if (event.data && event.data.flush) {',
    '        this._flush()',
    '        this.port.postMessage({ flushed: true })',
    '      }',
    '    }',
    '  }',
    '  _flush() {',
    '    if (this._bufferedSamples === 0) return',
    '    const merged = new Float32Array(this._bufferedSamples)',
    '    let offset = 0',
    '    for (const chunk of this._chunks) {',
    '      merged.set(chunk, offset)',
    '      offset += chunk.length',
    '    }',
    '    this._chunks = []',
    '    this._bufferedSamples = 0',
    '    const pcm16 = resampleTo16kMonoInt16(applyAutoGain(merged, this._gain), sampleRate)',
    '    this.port.postMessage({ pcm16: pcm16.buffer }, [pcm16.buffer])',
    '  }',
    '  process(inputs) {',
    '    const channel = inputs[0] && inputs[0][0]',
    '    if (channel && channel.length) {',
    '      this._chunks.push(channel.slice())',
    '      this._bufferedSamples += channel.length',
    '      if (this._bufferedSamples >= this._batchSamples) this._flush()',
    '    }',
    '    return true',
    '  }',
    '}',
    '',
    `registerProcessor('${WORKLET_NAME}', VoiceCaptureProcessor)`,
    '',
  ].join('\n')
}

function resolveAudioContextCtor(): typeof AudioContext {
  const w = window as unknown as { AudioContext?: typeof AudioContext; webkitAudioContext?: typeof AudioContext }
  const ctor = w.AudioContext ?? w.webkitAudioContext
  if (!ctor) throw new Error('this browser has no Web Audio API')
  return ctor
}

/** A context running at the recognizer's rate lets the browser resample the
    microphone with its own filtered resampler; the worklet then only
    converts to int16. Browsers that refuse the rate fall back to their
    default rate and the worklet's linear resampler. */
function createContextAt16k(Ctor: typeof AudioContext): AudioContext {
  try {
    return new Ctor({ sampleRate: 16000 })
  } catch {
    return new Ctor()
  }
}

/** The page is not a secure context, so the browser offers no microphone at
    all (no prompt either): Safari on a LAN `http://` address, for one. */
export const MIC_INSECURE = 'the microphone needs a secure (https) page'
/** The person, or a saved site setting, refused the microphone. */
export const MIC_DENIED = 'microphone access was denied'

/** `MIC_INSECURE` when this page can never reach the microphone, else null. */
export function micUnavailableReason(): typeof MIC_INSECURE | null {
  if (typeof window === 'undefined') return null
  const secure = window.isSecureContext !== false
  return secure && typeof navigator.mediaDevices?.getUserMedia === 'function' ? null : MIC_INSECURE
}

function permissionErrorMessage(err: unknown): string {
  if (err instanceof DOMException) {
    if (err.name === 'NotAllowedError' || err.name === 'PermissionDeniedError') {
      return MIC_DENIED
    }
    if (err.name === 'NotFoundError' || err.name === 'DevicesNotFoundError') {
      return 'no microphone was found'
    }
  }
  return 'could not access the microphone'
}

export interface CaptureChunk {
  pcm16: Int16Array
}

export interface StartCaptureOptions {
  onChunk: (chunk: CaptureChunk) => void
  /** The microphone hears nothing any more, or does again. */
  onSilence?: (silence: MicSilence | null) => void
}

/** How long the last sound may take to come, in turns: a page that is stuck when one is over still gets what waits before the next. */
const FLUSH_TURNS = 3
const FLUSH_TURN_MS = 100

export interface CaptureHandle {
  /** A tap on the microphone for meters such as the dictation waveform; it feeds nothing else. */
  analyser?: AnalyserNode
  /** Deliver the audio still buffered, then release the track, disconnect the graph and close the context. */
  stop: () => Promise<void>
}

export async function startCapture(options: StartCaptureOptions): Promise<CaptureHandle> {
  const unavailable = micUnavailableReason()
  if (unavailable) throw new Error(unavailable)
  // The context is made before the first await, while the tap's gesture
  // still counts: iOS Safari leaves a context made later suspended, and a
  // suspended context delivers no audio, so dictation heard nothing.
  const audioContext = createContextAt16k(resolveAudioContextCtor())
  let stream: MediaStream
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      // Not the browser's gain control: Chrome's turns the computer's own
      // input volume down for a loud voice and leaves it there, for every
      // other app too. `applyAutoGain` changes only this copy of the sound.
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: false },
    })
  } catch (err) {
    audioContext.close().catch(() => {})
    throw new Error(permissionErrorMessage(err))
  }
  try {
    if (audioContext.state === 'suspended') await audioContext.resume().catch(() => {})
    return await wireNodes(audioContext, stream, options)
  } catch (err) {
    for (const track of stream.getTracks()) track.stop()
    audioContext.close().catch(() => {})
    throw err
  }
}

async function wireNodes(
  audioContext: AudioContext,
  stream: MediaStream,
  options: StartCaptureOptions,
): Promise<CaptureHandle> {
  const source = audioContext.createMediaStreamSource(stream)
  const analyser = audioContext.createAnalyser()
  analyser.fftSize = 256
  analyser.smoothingTimeConstant = 0.5
  source.connect(analyser)
  const supportsWorklet = typeof AudioWorkletNode !== 'undefined' && 'audioWorklet' in audioContext

  let teardown: () => void
  let flush: () => Promise<void>

  if (supportsWorklet) {
    const blob = new Blob([buildWorkletModuleSource()], { type: 'application/javascript' })
    const url = URL.createObjectURL(blob)
    try {
      await audioContext.audioWorklet.addModule(url)
    } finally {
      URL.revokeObjectURL(url)
    }
    const node = new AudioWorkletNode(audioContext, WORKLET_NAME)
    let flushed: (() => void) | null = null
    node.port.onmessage = (event: MessageEvent) => {
      const data = event.data as { pcm16?: ArrayBuffer; flushed?: boolean }
      if (data.pcm16) options.onChunk({ pcm16: new Int16Array(data.pcm16) })
      if (data.flushed) flushed?.()
    }
    source.connect(node)
    flush = () =>
      new Promise<void>((resolve) => {
        let timer: number
        const wait = (turns: number) => {
          timer = window.setTimeout(() => (turns > 1 ? wait(turns - 1) : resolve()), FLUSH_TURN_MS)
        }
        wait(FLUSH_TURNS)
        flushed = () => {
          window.clearTimeout(timer)
          resolve()
        }
        node.port.postMessage({ flush: true })
      })
    teardown = () => {
      node.port.onmessage = null
      node.disconnect()
    }
  } else {
    const bufferSize = 4096
    const processor = audioContext.createScriptProcessor(bufferSize, 1, 1)
    let chunks: Float32Array[] = []
    let bufferedSamples = 0
    const gain = { gain: 1 }
    const batchSamples = Math.ceil((audioContext.sampleRate * BATCH_MS) / 1000)
    const emit = () => {
      if (bufferedSamples === 0) return
      const merged = new Float32Array(bufferedSamples)
      let offset = 0
      for (const chunk of chunks) {
        merged.set(chunk, offset)
        offset += chunk.length
      }
      chunks = []
      bufferedSamples = 0
      options.onChunk({ pcm16: resampleTo16kMonoInt16(applyAutoGain(merged, gain), audioContext.sampleRate) })
    }
    processor.onaudioprocess = (event: AudioProcessingEvent) => {
      const channel = event.inputBuffer.getChannelData(0)
      chunks.push(channel.slice())
      bufferedSamples += channel.length
      if (bufferedSamples >= batchSamples) emit()
    }
    source.connect(processor)
    processor.connect(audioContext.destination)
    flush = async () => emit()
    teardown = () => {
      processor.onaudioprocess = null
      processor.disconnect()
    }
  }

  const heard = new Float32Array(analyser.fftSize)
  const hasSound = () => {
    analyser.getFloatTimeDomainData(heard)
    return heard.some((sample) => sample !== 0)
  }
  const unwatch = watchMicrophone(stream.getAudioTracks()[0], audioContext, hasSound,
    (silence) => options.onSilence?.(silence))
  let stopped = false
  return {
    analyser,
    stop: async () => {
      if (stopped) return
      stopped = true
      unwatch()
      await flush()
      teardown()
      source.disconnect()
      for (const track of stream.getTracks()) track.stop()
      audioContext.close().catch(() => {})
    },
  }
}

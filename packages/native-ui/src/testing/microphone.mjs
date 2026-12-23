/**
 * The microphone of the test host (catalog.json › media.mic): one recording
 * at a time, its sound heard as the fake clock runs (what `speak` said, else
 * silence) and sent in chunks, one call at a time and in order, to the
 * function of `calls` that `micSend` names.
 */

import { Buffer } from 'node:buffer'
import { catalog } from './protocol.mjs'

/** 16-bit mono PCM at 16,000 Hz. */
export const RATE = 16_000
const PER_MS = RATE / 1000
/** What one call carries at most, what the host keeps for a `micSend` to come or a slow engine, and how long. */
const MAX_CALL = 2_000 * PER_MS
const MAX_KEPT = 10_000 * PER_MS
const KEPT_MS = 10_000
/** No page nor widget of the app on screen for this long: `left`. */
const LEFT_MS = 1_000

const whole = (v, fallback, min, max) => (Number.isInteger(v) ? Math.min(max, Math.max(min, v)) : fallback)

/** The args of a call: a string equal to a placeholder becomes its value, at any depth (as RemoteScreen's wire). */
function fill(template, values) {
  if (typeof template === 'string') return Object.hasOwn(values, template) ? values[template] : template
  if (Array.isArray(template)) return template.map((v) => fill(v, values))
  if (template === null || typeof template !== 'object') return template
  return Object.fromEntries(Object.entries(template).map(([k, v]) => [k, fill(v, values)]))
}

/** `ms` of a steady tone: sound that is not silence, the same every time. */
export function tone(ms) {
  return Int16Array.from({ length: Math.round(ms * PER_MS) }, (_, i) =>
    Math.round(8_000 * Math.sin((2 * Math.PI * 440 * i) / RATE)),
  )
}

export class Microphone {
  /** @param host the TestHost: its clock, whether the app is on screen, its `calls` and its answers. */
  constructor(host) {
    this.host = host
    /** Every recording of the test, as `TestHost.recordings` shows them. */
    this.recordings = []
    /** The one that runs, or null. */
    this.running = null
    /** What is said and not heard yet. */
    this.voice = []
    this.leftSince = null
    /** Recordings with something still to do: a chunk to send, a request to answer. */
    this.open = new Map()
  }

  start({ seconds, chunkMs }) {
    const limits = catalog.limits
    const recording = {
      id: this.recordings.length + 1,
      seconds: whole(seconds, limits.micSecondsDefault, 1, limits.micSecondsMax),
      chunkMs: whole(chunkMs, 200, 100, 2_000),
      to: null,
      chunks: [],
      ended: null,
    }
    this.recordings.push(recording)
    this.open.set(recording.id, {
      recording,
      startedAt: this.host.clock,
      heard: 0,
      kept: [],
      waiting: 0,
      calling: false,
      asked: [],
      keptUntil: Number.POSITIVE_INFINITY,
    })
    this.running = recording
    this.voice = []
    return { id: recording.id, rate: RATE }
  }

  /** `micSend`: why it can't be, or null. */
  sendTo(id, to) {
    const recording = this.recordings[id - 1]
    if (!recording) return `there is no recording ${id}`
    if (recording.to) return `recording ${id} goes somewhere already`
    const state = this.open.get(id)
    if (!state) return `recording ${id} is over`
    recording.to = { fn: to.fn, args: to.args ?? {} }
    state.keptUntil = Number.POSITIVE_INFINITY
    this._send(state)
    return null
  }

  /** `micStop` and `micDone`: `answer` runs once the recording ended and its last chunk was answered. */
  whenOver(id, answer) {
    const state = this.open.get(id)
    if (state) state.asked.push(answer)
    else answer(this.recordings[id - 1]?.ended ?? null)
  }

  /** The recording that runs ends: `reason` a micEnd name. */
  end(reason, message) {
    const recording = this.running
    if (!recording) return
    const state = this.open.get(recording.id)
    this._listen(state)
    recording.ended = { reason, seconds: state.heard / RATE, ...(message === undefined ? {} : { message }) }
    this.running = null
    this.voice = []
    if (reason === 'failed') return this._over(state)
    if (!recording.to) state.keptUntil = this.host.clock + KEPT_MS
    this._send(state)
  }

  /** The clock got here: the running recording has the sound up to now, and ends when it is time. */
  hear() {
    const { clock } = this.host
    for (const state of [...this.open.values()]) if (clock >= state.keptUntil) this._over(state)
    if (!this.running) return
    const state = this.open.get(this.running.id)
    this._listen(state)
    this._send(state)
    if (state.waiting > MAX_KEPT) {
      const what = this.running.to ? 'the engine is too slow' : 'nobody said where it goes'
      return this.end('failed', `10 s of sound waited: ${what}`)
    }
    if (clock >= state.startedAt + this.running.seconds * 1000) this.end('limit')
  }

  /** Whether the app is still there for the recording that runs. */
  look() {
    if (!this.running) return
    if (this.host.envState.visible === false) return this.end('left')
    if (this.host.deck.length || this.host.widgetMounts.size) this.leftSince = null
    else {
      this.leftSince ??= this.host.clock
      if (this.host.clock >= this.leftSince + LEFT_MS) this.end('left')
    }
  }

  /** When something happens next, on the fake clock. */
  next() {
    let next = Number.POSITIVE_INFINITY
    for (const state of this.open.values()) next = Math.min(next, state.keptUntil)
    if (!this.running) return next
    const { startedAt } = this.open.get(this.running.id)
    const { chunkMs, seconds } = this.running
    const chunk = startedAt + (Math.floor((this.host.clock - startedAt) / chunkMs) + 1) * chunkMs
    const left = this.leftSince === null ? Number.POSITIVE_INFINITY : this.leftSince + LEFT_MS
    return Math.min(next, chunk, startedAt + seconds * 1000, left)
  }

  /** What was heard since the last time is kept. */
  _listen(state) {
    const until = Math.min(this.host.clock, state.startedAt + state.recording.seconds * 1000)
    const count = Math.round((until - state.startedAt) * PER_MS) - state.heard
    if (count <= 0) return
    state.kept.push(this._sound(count))
    state.heard += count
    state.waiting += count
  }

  /** The next `count` samples: what is being said, then silence. */
  _sound(count) {
    const out = new Int16Array(count)
    let at = 0
    while (at < count && this.voice.length) {
      const said = this.voice[0]
      const part = said.subarray(0, count - at)
      out.set(part, at)
      at += part.length
      if (part.length === said.length) this.voice.shift()
      else this.voice[0] = said.subarray(part.length)
    }
    return out
  }

  _take(state, count) {
    const out = new Int16Array(count)
    let at = 0
    while (at < count) {
      const first = state.kept[0]
      const part = first.subarray(0, count - at)
      out.set(part, at)
      at += part.length
      if (part.length === first.length) state.kept.shift()
      else state.kept[0] = first.subarray(part.length)
    }
    state.waiting -= count
    return out
  }

  /** Sends the next chunk, when there is one and no call is on its way. */
  _send(state) {
    const { recording } = state
    if (state.calling || !recording.to) return
    const chunk = recording.chunkMs * PER_MS
    const ended = recording.ended !== null
    const last = ended && state.waiting <= MAX_CALL
    if (!ended && state.waiting < chunk) return
    // What waited goes together: whole chunks, and at the end all there is.
    const most = Math.min(state.waiting, MAX_CALL)
    const sound = this._take(state, ended ? most : Math.floor(most / chunk) * chunk)
    const pcm = Buffer.from(sound.buffer, sound.byteOffset, sound.byteLength).toString('base64')
    const seq = recording.chunks.length
    const args = fill(recording.to.args, { $seq: seq, $pcm: pcm, $last: last })
    recording.chunks.push({ seq, ms: sound.length / PER_MS, last, args })
    state.calling = true
    const call = async () => this.host._invoke(recording.to.fn, structuredClone(args))
    // A call that fails goes once more.
    this.host._track(
      call()
        .catch(call)
        .then(
          () => {
            state.calling = false
            if (last) this._over(state)
            else this._send(state)
          },
          (err) => {
            state.calling = false
            const message = `${recording.to.fn} failed twice: ${err?.message ?? err}`
            if (recording.ended) this._over(state)
            else this.end('failed', message)
          },
        ),
    )
  }

  /** Nothing more goes out: whoever asked is answered. */
  _over(state) {
    if (!this.open.delete(state.recording.id)) return
    for (const answer of state.asked.splice(0)) answer(state.recording.ended)
  }
}

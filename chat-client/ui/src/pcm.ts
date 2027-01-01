/** Sound as the Voice worker takes it: 16,000 samples a second, one channel, 16 bits. */

export const RATE = 16_000
/** So many bars a second are drawn of it. */
export const BARS = 6

/** How many samples of the lower of both rates a filter reaches to each side. */
const REACH = 16
/** A little under half of the lower rate: above it a tone would come back as another one. */
const PASS = 0.45

/**
 * Brings a stream from the rate of a microphone to `RATE`, piece by piece, without a seam between them. What the lower
 * rate can not carry is filtered out first (a windowed sinc): left in, an "s" at 48 kHz becomes a whistle at 16.
 */
export class Resampler {
  readonly #from: number
  readonly #half: number
  readonly #cut: number
  /** The filter for each place between two samples. A rate in whole numbers has few of them. */
  readonly #filters = new Map<number, Float32Array>()
  #kept: Float32Array
  /** Of the next sample that goes out: how many have gone out, and where in `#kept` it is, in parts of `RATE`. */
  #at: number

  constructor(from: number) {
    this.#from = Math.round(from)
    this.#cut = (PASS * Math.min(this.#from, RATE)) / this.#from
    this.#half = Math.ceil((REACH * this.#from) / Math.min(this.#from, RATE))
    this.#kept = new Float32Array(this.#half)
    this.#at = this.#half * RATE
  }

  push(sound: Float32Array): Float32Array {
    if (this.#from === RATE) return sound
    const all = new Float32Array(this.#kept.length + sound.length)
    all.set(this.#kept)
    all.set(sound, this.#kept.length)
    const out: number[] = []
    for (;;) {
      const whole = Math.floor(this.#at / RATE)
      if (whole + this.#half >= all.length) break
      const filter = this.#filter(this.#at - whole * RATE)
      let sum = 0
      for (let i = 0, from = whole - this.#half + 1; i < filter.length; i++) sum += filter[i] * all[from + i]
      out.push(sum)
      this.#at += this.#from
    }
    const gone = Math.max(0, Math.floor(this.#at / RATE) - this.#half)
    this.#kept = all.slice(gone)
    this.#at -= gone * RATE
    return Float32Array.from(out)
  }

  /** What still waits for the samples after it. */
  end(): Float32Array {
    return this.#from === RATE ? new Float32Array(0) : this.push(new Float32Array(this.#half))
  }

  #filter(part: number): Float32Array {
    const known = this.#filters.get(part)
    if (known) return known
    const filter = new Float32Array(this.#half * 2)
    let sum = 0
    for (let i = 0; i < filter.length; i++) {
      const x = i - this.#half + 1 - part / RATE
      const turn = 2 * Math.PI * this.#cut * x
      const sinc = x === 0 ? 1 : Math.sin(turn) / turn
      // Blackman's window.
      const w = Math.PI * (x / this.#half)
      filter[i] = sinc * (0.42 + 0.5 * Math.cos(w) + 0.08 * Math.cos(2 * w))
      sum += filter[i]
    }
    // As loud as it came in.
    for (let i = 0; i < filter.length; i++) filter[i] /= sum
    this.#filters.set(part, filter)
    return filter
  }
}

/** A voice is about this strong, of 1. */
const VOICE = 0.1
/** Weaker than that it is the room, and stays as it is. */
const ROOM = 0.004
const MOST_LIFT = 8

/**
 * Lifts a quiet voice, or one across the desk: whoever writes the words down hears nothing in it else. It goes down at
 * once when the voice gets louder, and up slowly, so that a pause does not bring up the noise of the room.
 */
export class Lift {
  #by = 1

  push(sound: Float32Array): Float32Array {
    let sum = 0
    let peak = 0
    for (const s of sound) {
      sum += s * s
      peak = Math.max(peak, Math.abs(s))
    }
    const strength = Math.sqrt(sum / Math.max(1, sound.length))
    const from = this.#by
    if (strength > ROOM) {
      const want = Math.max(1, Math.min(MOST_LIFT, VOICE / strength, 0.95 / peak))
      this.#by = want < from ? want : from + (want - from) * 0.1
    }
    const by = this.#by - from
    if (from === 1 && by === 0) return sound
    // From one piece to the next without a click.
    return sound.map((s, i) => Math.max(-1, Math.min(1, s * (from + (by * i) / sound.length))))
  }
}

/** The bytes of it, the lower one first on every machine. */
export function pcm16(sound: Float32Array): Uint8Array {
  const bytes = new Uint8Array(sound.length * 2)
  const view = new DataView(bytes.buffer)
  for (let i = 0; i < sound.length; i++) {
    const s = Math.max(-1, Math.min(1, sound[i]))
    view.setInt16(i * 2, Math.round(s < 0 ? s * 0x8000 : s * 0x7fff), true)
  }
  return bytes
}

/** How loud it is as one hears it, 0 to 1: a quiet room is nothing, a voice near the microphone most of it. */
export function loud(sound: Float32Array): number {
  let sum = 0
  for (const s of sound) sum += s * s
  const strength = Math.sqrt(sum / Math.max(1, sound.length))
  if (strength === 0) return 0
  const part = Math.max(0, Math.min(1, (20 * Math.log10(strength) + 50) / 38))
  // What is louder stands out: a voice goes up and down by a few decibels only.
  return part ** 1.6
}

/** As many bars as there is room for: each is the loudest of those it stands for. */
export function barsOf(peaks: readonly number[], most: number): number[] {
  const many = Math.min(most, peaks.length)
  return Array.from({ length: many }, (_, i) =>
    Math.max(...peaks.slice(Math.floor((i * peaks.length) / many), Math.floor(((i + 1) * peaks.length) / many))),
  )
}

/** "0:08", "12:30". */
export const clock = (seconds: number): string =>
  `${Math.floor(seconds / 60)}:${String(Math.floor(seconds) % 60).padStart(2, '0')}`

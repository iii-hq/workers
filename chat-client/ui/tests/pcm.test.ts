import { describe, expect, it } from 'vitest'
import { barsOf, clock, Lift, loud, pcm16, RATE, Resampler } from '../src/pcm'

const tone = (hertz: number, rate: number, seconds: number, strength = 0.5) =>
  Float32Array.from(
    { length: Math.round(rate * seconds) },
    (_, i) => strength * Math.sin((2 * Math.PI * hertz * i) / rate),
  )
const strength = (sound: Float32Array) => Math.sqrt(sound.reduce((sum, s) => sum + s * s, 0) / sound.length)
/** Without its beginning and its end, where the filter still waits for the sound beside it. */
const middle = (sound: Float32Array) => sound.subarray(400, sound.length - 400)
const through = (sound: Float32Array, rate: number, piece: number) => {
  const resampler = new Resampler(rate)
  const out: number[] = []
  for (let at = 0; at < sound.length; at += piece) out.push(...resampler.push(sound.slice(at, at + piece)))
  out.push(...resampler.end())
  return Float32Array.from(out)
}

describe('the sound of a microphone at 16 kHz', () => {
  it.each([8_000, 22_050, 44_100, 48_000, 96_000])('has the length and the strength it had at %i', (rate) => {
    const out = through(tone(440, rate, 1), rate, 128)
    expect(Math.abs(out.length - RATE)).toBeLessThanOrEqual(1)
    expect(strength(middle(out))).toBeCloseTo(strength(tone(440, RATE, 1)), 2)
    // The same tone: as many times through nothing.
    const turns = [...out].filter((s, i) => i > 0 && s >= 0 !== out[i - 1] >= 0).length
    expect(Math.abs(turns - 880)).toBeLessThanOrEqual(3)
  })
  it('does not turn what is too high for it into another tone', () => {
    // At 16 kHz a tone of 11 kHz would be heard as one of 5.
    expect(strength(middle(through(tone(11_000, 48_000, 1), 48_000, 1_024)))).toBeLessThan(0.002)
    expect(strength(middle(through(tone(6_000, 48_000, 1), 48_000, 1_024)))).toBeGreaterThan(0.33)
  })
  it('has no seam, however the pieces come', () => {
    const sound = tone(700, 44_100, 0.4)
    const whole = through(sound, 44_100, sound.length)
    const pieces = through(sound, 44_100, 97)
    expect(pieces.length).toBe(whole.length)
    for (let i = 0; i < whole.length; i += 13) expect(pieces[i]).toBeCloseTo(whole[i], 5)
  })
  it('leaves what has the rate already as it is', () => {
    const sound = tone(440, RATE, 0.1)
    expect(new Resampler(RATE).push(sound)).toBe(sound)
  })
})

describe('a quiet voice', () => {
  it('is lifted, a loud one and the room are not', () => {
    const last = (sound: Float32Array) => {
      const lift = new Lift()
      let out = sound
      for (let i = 0; i < 60; i++) out = lift.push(sound)
      return strength(out) / strength(sound)
    }
    expect(last(tone(300, RATE, 0.05, 0.02))).toBeGreaterThan(6)
    expect(last(tone(300, RATE, 0.05, 0.6))).toBe(1)
    expect(last(tone(300, RATE, 0.05, 0.002))).toBe(1)
  })
  it('never becomes louder than there is room for', () => {
    const lift = new Lift()
    for (let i = 0; i < 60; i++) lift.push(tone(300, RATE, 0.05, 0.02))
    expect(Math.max(...lift.push(tone(300, RATE, 0.05, 1)))).toBeLessThanOrEqual(1)
  })
})

describe('what is made of it', () => {
  it('is 16 bits, the lower byte first', () => {
    expect([...pcm16(Float32Array.of(0, 1, -1, 2, 0.5))]).toEqual([0, 0, 0xff, 0x7f, 0, 0x80, 0xff, 0x7f, 0, 0x40])
  })
  it('says how loud it is', () => {
    expect(loud(new Float32Array(100))).toBe(0)
    expect(loud(new Float32Array(0))).toBe(0)
    expect(loud(tone(440, RATE, 0.1, 0.001))).toBe(0)
    expect(loud(tone(440, RATE, 0.1, 0.1))).toBeGreaterThan(0.5)
    expect(loud(tone(440, RATE, 0.1, 1))).toBe(1)
  })
  it('is drawn with as many bars as there is room for, each the loudest of its part', () => {
    expect(barsOf([1, 9, 2, 3, 8, 1], 3)).toEqual([9, 3, 8])
    expect(barsOf([1, 2], 30)).toEqual([1, 2])
    expect(barsOf([], 30)).toEqual([])
    expect(
      barsOf(
        Array.from({ length: 64 }, (_, i) => i),
        30,
      ),
    ).toHaveLength(30)
  })
  it('has a time', () => {
    expect([0, 8.9, 60, 299.99].map(clock)).toEqual(['0:00', '0:08', '1:00', '4:59'])
  })
})

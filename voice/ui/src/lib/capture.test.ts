import { describe, expect, it } from 'vitest'
import { applyAutoGain, resampleTo16kMonoInt16 } from './capture'

describe('resampleTo16kMonoInt16', () => {
  it('keeps length unchanged when already 16kHz', () => {
    const input = new Float32Array([0, 0.25, -0.25, 1, -1])
    const out = resampleTo16kMonoInt16(input, 16000)
    expect(out.length).toBe(input.length)
  })

  it('clamps out-of-range samples to the int16 extremes', () => {
    const out = resampleTo16kMonoInt16(new Float32Array([2, -2, 0]), 16000)
    expect(out[0]).toBe(32767)
    expect(out[1]).toBe(-32768)
    expect(out[2]).toBe(0)
  })

  it('downsamples 48kHz to exactly 1600 samples for a 100ms batch', () => {
    const inputRate = 48000
    const input = new Float32Array(inputRate / 10)
    for (let i = 0; i < input.length; i++) {
      input[i] = Math.sin((i / inputRate) * 2 * Math.PI * 440)
    }
    const out = resampleTo16kMonoInt16(input, inputRate)
    expect(out.length).toBe(1600)
  })

  it('produces silence for a silent input', () => {
    const out = resampleTo16kMonoInt16(new Float32Array(4800), 48000)
    expect(out.every((sample) => sample === 0)).toBe(true)
  })

  it('is pure: the same input always produces the same output', () => {
    const input = new Float32Array([0.1, -0.4, 0.9, -0.9, 0.02])
    const a = resampleTo16kMonoInt16(input, 44100)
    const b = resampleTo16kMonoInt16(input, 44100)
    expect(Array.from(a)).toEqual(Array.from(b))
    expect(input).toEqual(new Float32Array([0.1, -0.4, 0.9, -0.9, 0.02]))
  })
})

describe('applyAutoGain', () => {
  const tone = (amplitude: number, n = 1600) =>
    Float32Array.from({ length: n }, (_, i) => amplitude * Math.sin((2 * Math.PI * 220 * i) / 16000))
  const rms = (a: Float32Array) => Math.sqrt(a.reduce((s, v) => s + v * v, 0) / a.length)

  it('lifts a quiet voice toward speech level over a few batches', () => {
    const state = { gain: 1 }
    let out: Float32Array = tone(0.02)
    for (let i = 0; i < 12; i++) out = applyAutoGain(tone(0.02), state)
    expect(state.gain).toBeGreaterThan(4)
    expect(rms(out)).toBeGreaterThan(0.06)
  })

  it('never lifts the noise floor', () => {
    const state = { gain: 1 }
    for (let i = 0; i < 10; i++) applyAutoGain(tone(0.003), state)
    expect(state.gain).toBe(1)
  })

  it('drops the gain at once when the voice gets loud, without clipping', () => {
    const state = { gain: 8 }
    const out = applyAutoGain(tone(0.5), state)
    expect(state.gain).toBeLessThanOrEqual(1.9)
    expect(Math.max(...out.map(Math.abs))).toBeLessThanOrEqual(1)
  })

  it('leaves a normal voice untouched', () => {
    const input = tone(0.3)
    expect(applyAutoGain(input, { gain: 1 })).toBe(input)
  })
})

import { describe, expect, it } from 'vitest'
import { codecOf, createSplitter } from './frames'

const frame = (tag: number, payload: number[]) => [0, 0, 0, payload.length + 1, tag, ...payload]

describe('createSplitter', () => {
  const stream = new Uint8Array([
    ...frame(5, [123, 125]),
    ...frame(2, [1, 2, 3]),
    ...frame(6, []),
    ...frame(0x44, [9]),
    ...frame(3, [4]),
  ])

  it('puts frames together however they were cut, and passes over what it does not know', () => {
    for (const size of [1, 4, 5, 7, stream.length]) {
      const split = createSplitter()
      const frames = []
      for (let at = 0; at < stream.length; at += size) frames.push(...split(stream.slice(at, at + size)))
      expect(frames.map((f) => [f.kind, [...f.payload]])).toEqual([
        ['meta', [123, 125]],
        ['key', [1, 2, 3]],
        ['delta', [4]],
      ])
    }
  })
})

describe('codecOf', () => {
  it('reads profile and level', () => {
    expect(codecOf(new Uint8Array([1, 0x64, 0x00, 0x2a, 0xff]))).toBe('avc1.64002a')
  })
})

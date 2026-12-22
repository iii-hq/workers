/** The vectors the hosts test their own code with: up to date with the reference implementations, which hold to the rules of catalog.json. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import { generateVectors, literalText, placeRegion, readRegion, tokensOf, wordsDiff } from '../scripts/gen-vectors.mjs'
import { LIMITS } from '../src/generated/catalog'
import { regionAround } from '../src/region'
import { pkg } from './helpers'

const read = (rel: string) => readFileSync(join(pkg, rel), 'utf8')

interface Segment {
  kind: 'same' | 'gone' | 'new'
  text: string
}
const words: { name: string; before: string; after: string; segments: Segment[] }[] = JSON.parse(
  read('vectors/words.json'),
)
const regions: {
  name: string
  box: [number, number]
  picture: [number, number]
  region: unknown
  scale: number
  x: number
  y: number
  view: [number, number, number, number]
}[] = JSON.parse(read('vectors/region.json'))

const chats: { name: string; text: string; literal: string }[] = JSON.parse(read('vectors/chat.json'))

const joined = (segments: Segment[], ...kinds: string[]) =>
  segments
    .filter((s) => kinds.includes(s.kind))
    .map((s) => s.text)
    .join('')

describe('the vector files', () => {
  it('are up to date (run `node scripts/gen-vectors.mjs` after changing a rule or a case)', () => {
    for (const [rel, text] of generateVectors()) expect(read(rel), rel).toBe(text)
  })
})

describe('words.json', () => {
  it('has the two texts in its segments, the white space that stayed as the new one has it', () => {
    expect(words.length).toBeGreaterThanOrEqual(30)
    for (const { name, before, after, segments } of words) {
      expect(joined(segments, 'same', 'new'), name).toBe(after)
      const old = joined(segments, 'same', 'gone')
      expect(old.replace(/\s+/g, ' '), name).toBe(before.replace(/\s+/g, ' '))
      segments.forEach((s, i) => {
        expect(s.text, name).not.toBe('')
        // Between two stretches that stayed: one that went at most, then one that came.
        const next = segments[i + 1]?.kind
        if (s.kind === 'same') expect(next, name).not.toBe('same')
        if (s.kind === 'gone') expect(next, name).not.toBe('gone')
        if (s.kind === 'new') expect(next === undefined || next === 'same', name).toBe(true)
      })
    }
  })

  it('cuts a text into words, marks and white space', () => {
    expect(tokensOf('(Did  it, e.g. on staging.acme.test?!) “now”')).toEqual([
      ...['(', 'Did', '  ', 'it', ',', ' ', 'e.g', '.', ' ', 'on', ' ', 'staging.acme.test', '?', '!', ')', ' '],
      ...['“', 'now', '”'],
    ])
    expect(tokensOf('...')).toEqual(['.', '.', '.'])
    expect(tokensOf('')).toEqual([])
  })

  it('keeps words, not the white space between them', () => {
    expect(wordsDiff('Prices are stored as decimals.', 'Prices are stored in cents, never as decimals.')).toEqual([
      { kind: 'same', text: 'Prices are stored ' },
      { kind: 'new', text: 'in cents, never ' },
      { kind: 'same', text: 'as decimals.' },
    ])
  })
})

describe('region.json', () => {
  it('shows the whole region, never past maxZoom, and no gap where the picture is larger than the box', () => {
    for (const { name, box, picture, region, scale, x, y, view } of regions) {
      const whole = Math.min(box[0] / picture[0], box[1] / picture[1])
      expect(scale, name).toBeGreaterThanOrEqual(whole - 1e-6)
      expect(scale, name).toBeLessThanOrEqual(whole * LIMITS.maxZoom + 1e-6)
      const at = [x, y]
      for (const side of [0, 1]) {
        const size = picture[side] * scale
        if (size > box[side] + 1e-6) {
          expect(at[side], name).toBeLessThanOrEqual(1e-6)
          expect(at[side] + size, name).toBeGreaterThanOrEqual(box[side] - 1e-6)
        } else expect(at[side] * 2 + size, name).toBeCloseTo(box[side], 5)
      }
      const wanted = readRegion(region) ?? [0, 0, 1, 1]
      if (scale > whole * LIMITS.maxZoom - 1e-6) continue
      for (const side of [0, 1]) {
        expect(view[side], name).toBeLessThanOrEqual(wanted[side] + 1e-6)
        expect(view[side] + view[side + 2], name).toBeGreaterThanOrEqual(wanted[side] + wanted[side + 2] - 1e-6)
      }
    }
  })

  it('reads what regionAround makes', () => {
    const { view } = placeRegion([360, 270], [1200, 900], regionAround(0.95, 0.5, 0.25))
    expect(view).toEqual([0.75, 0.375, 0.25, 0.25])
  })
})

describe('chat.json', () => {
  /** Who reads more than words in a message, as each of them finds it. */
  const readers: Record<string, RegExp> = {
    'a file (the composers)': /#file\(([^)]+)\)/,
    'a function (the composers)': /@fn\(([^)\s]+)\)/,
    'a mention (crates/mention-contract, ade/web/src/lib/mentions/token.ts)':
      /(?<![\p{L}\p{N}_])@[a-z][a-z0-9-]*\(id="(?:(?:[^"\\]|\\.)*"|[^"\\)]+)\)/u,
    'a path (a harness)': /(?:^|[\s([{])@(?:"[^"]+"|[/~.]\S*)/,
    'a skill (ade/web/src/lib/slash-commands.ts)': /(?<=^|[\s(])\/skill:[\w-]+/,
    'a command (the composers, the harness, its agents)': /^[\s\u0085\u200B]*\/[\p{L}\p{N}_:.-]+(?:\s|$)/u,
  }
  const found = (text: string) => Object.keys(readers).filter((who) => readers[who].test(text))

  it('leaves nothing for any reader, and the words as they were', () => {
    expect(chats.length).toBeGreaterThanOrEqual(50)
    for (const { name, text, literal } of chats) {
      expect(found(literal), name).toEqual([])
      expect(literal.replaceAll('\u2060', ''), name).toBe(text.replaceAll('\u2060', ''))
      expect(literalText(literal), name).toBe(literal)
    }
  })

  it('has a case for each reader, and touches only what one of them finds', () => {
    expect([...new Set(chats.flatMap(({ text }) => found(text)))].sort()).toEqual(Object.keys(readers).sort())
    // An opening alone is held too: the rest may be typed after it.
    const touched = chats.filter(({ text, literal }) => text !== literal && !found(text).length)
    expect(touched.map(({ name }) => name)).toEqual(['a file with no end'])
    for (const { name, text, literal } of chats) if (/: nobody/.test(name)) expect(literal, name).toBe(text)
  })

  it('shows the word joiner to whoever reads the file', () => {
    expect(read('vectors/chat.json')).toContain('\\u2060')
    expect(read('vectors/chat.json')).not.toMatch(/[\u200B\u2060\uFEFF]/)
  })
})

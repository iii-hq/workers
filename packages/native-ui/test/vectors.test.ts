/** The vectors the hosts test their own code with: up to date with the reference implementations, which hold to the rules of catalog.json. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import {
  generateVectors,
  literalText,
  placeRegion,
  readRegion,
  spaceBefore,
  tokensOf,
  wordsDiff,
} from '../scripts/gen-vectors.mjs'
import { LIMITS } from '../src/generated/catalog'
import { regionAround } from '../src/region'
import { pkg } from './helpers'

const read = (rel: string) => readFileSync(join(pkg, rel), 'utf8')

interface Segment {
  kind: 'same' | 'gone' | 'new'
  text: string
}
const words: { name: string; before: string; after: string; segments: Segment[]; spaceBefore?: number[] }[] =
  JSON.parse(read('vectors/words.json'))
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

  it('marks where what went touches what came, and only there', () => {
    const touches = (a: Segment | undefined, b: Segment) =>
      a?.kind === 'gone' && b.kind === 'new' && /\S$/.test(a.text) && /^\S/.test(b.text)
    for (const { name, segments, spaceBefore: marked = [] } of words) {
      expect(marked, name).toEqual(segments.flatMap((s, i) => (touches(segments[i - 1], s) ? [i] : [])))
    }
    expect(words.flatMap((w) => w.spaceBefore ?? [])).toHaveLength(31)
    expect(spaceBefore(wordsDiff('at 03:00 daily', 'at 04:30 daily'))).toEqual([2])
    expect(spaceBefore(wordsDiff('Leo is in', 'Leo'))).toEqual([])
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
  /** What Claude Code drops before it reads a message (tried on 2.1.355). */
  const unseen = /\p{Default_Ignorable_Code_Point}/gu
  /** Who reads more than words in a message, as each of them finds it. */
  const readers: Record<string, (text: string) => boolean> = {
    'a file (the composers)': (text) => /#file\(([^)]+)\)/.test(text),
    'a function (the composers)': (text) => /@fn\(([^)\s]+)\)/.test(text),
    'a mention (crates/mention-contract, ade/web/src/lib/mentions/token.ts)': (text) =>
      /(?<![\p{L}\p{N}_])@[a-z][a-z0-9-]*\(id="(?:(?:[^"\\]|\\.)*"|[^"\\)]+)\)/u.test(text),
    'a skill (ade/web/src/lib/slash-commands.ts)': (text) => /(?<=^|[\s(])\/skill:[\w-]+/.test(text),
    'a file (Claude Code)': (text) => /(?:^|\s)@(?:[/~."]|\S*\/\.)/.test(text.replace(unseen, '')),
    'a resource of an MCP server (Claude Code)': (text) => /(?:^|\s)@\S+:\S+\b/.test(text.replace(unseen, '')),
    'an agent (Claude Code)': (text) => /(?:^|\s)@agent-[\w:.@-]*\w/.test(text.replace(unseen, '')),
    'a command (Claude Code; provider-claude-code typed_refusal, acp-client may_read_as_slash)': (text) =>
      /^\s*[/!&]/.test(text) || /^\s*[/!&]/.test(text.replace(unseen, '')),
    // biome-ignore lint/suspicious/noControlCharactersInRegex: they are what is looked for
    'a key (a terminal)': (text) => /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x9f]/.test(text),
  }
  /** A composer keeps U+FFFC for the place of a pill and takes it out of a text: everyone reads what is left. */
  const composed = (text: string) => text.replace(/\uFFFC/g, '')
  const found = (text: string) => Object.keys(readers).filter((who) => readers[who](composed(text)))
  /** A text without what makes one literal. */
  const bare = (text: string) => text.replace(/[^\P{Cc}\t\n\r]|\uFFFC|\u2060|\\(?=[/!&@])/gu, '')

  it('leaves nothing for any reader, and the words as they were', () => {
    expect(chats.length).toBeGreaterThanOrEqual(75)
    for (const { name, text, literal } of chats) {
      expect(found(literal), name).toEqual([])
      expect(bare(literal), name).toBe(bare(text))
      expect(literalText(literal), name).toBe(literal)
    }
  })

  it('has a case for each reader, and touches only what one of them finds', () => {
    expect([...new Set(chats.flatMap(({ text }) => found(text)))].sort()).toEqual(Object.keys(readers).sort())
    const touched = chats.filter(({ text, literal }) => text !== literal && !found(text).length)
    expect(touched.map(({ name }) => name)).toEqual([
      // An opening alone is held too: the rest may be typed after it.
      'a file with no end',
      'files in brackets',
      'a file behind an emoji: held, though nobody reads it',
      'a command behind an emoji: held, though nobody reads it',
    ])
    for (const { name, text, literal } of chats) if (/: nobody/.test(name)) expect(literal, name).toBe(text)
  })

  it('holds the same whatever nobody sees is put around the signs', () => {
    const hidden = [
      '\u00ad',
      '\u034f',
      '\u061c',
      '\u115f',
      '\u17b4',
      '\u180b',
      '\u200b',
      '\u200d',
      '\u2060',
      '\u3164',
      '\ufe0f',
    ]
    for (const x of [
      ...hidden,
      '\ufeff',
      '\uffa0',
      '\u{1d173}',
      '\u{e0041}',
      '\u{e0100}',
      '\ufffc',
      '\u0007',
      '\u001b',
    ]) {
      for (const text of [
        `${x}/a`,
        ` ${x}!a`,
        `a ${x}@/b`,
        `a @${x}/b`,
        `a @b/${x}../c`,
        `(@b/c/${x}.d`,
        `@${x}"b c"`,
        `a @b${x}:${x}c`,
        `@${x}agent${x}-${x}b`,
      ]) {
        expect(found(literalText(text)), JSON.stringify(text)).toEqual([])
        expect(literalText(text), JSON.stringify(text)).toContain('\\')
      }
    }
  })

  it('shows the word joiner to whoever reads the file', () => {
    expect(read('vectors/chat.json')).toContain('\\u2060')
    expect(read('vectors/chat.json')).not.toMatch(/\p{Default_Ignorable_Code_Point}|(?!\n)\p{Cc}/u)
  })
})

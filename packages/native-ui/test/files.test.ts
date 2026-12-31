/** vectors/files.json holds to media.files and media.pieces of catalog.json, checked from outside the rules that made it. */
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { describe, expect, it } from 'vitest'
import catalog from '../catalog.json'
import * as rules from '../src/files.mjs'
import { LIMITS } from '../src/generated/catalog'
import { pkg } from './helpers'

type Named = { name: string }
interface Chosen extends Named {
  mime: string
  size: number
  opens?: boolean
}
type Piece = [begins: number, long: number]

const vectors = JSON.parse(readFileSync(join(pkg, 'vectors/files.json'), 'utf8')) as {
  names: (Named & {
    given: string | null
    mime: string
    at?: string
    ending?: string | null
    before?: string[]
    told: string
  })[]
  types: (Named & { said: string | null; ending: string | null; mime: string })[]
  accepts: (Named & {
    accept: unknown
    valid: boolean
    files?: { name: string; mime: string; fits: boolean }[]
  })[]
  ways: (Named & { accept: string[] | null; ways: string[]; takes?: 'photo' | 'video' })[]
  picks: (Named & {
    accept?: string[] | null
    max?: number
    maxBytes?: number
    kept?: { files: number; bytes: number }
    chosen: Chosen[]
    files?: number[]
    refused?: { name: string; why: string }[]
    quota?: true
  })[]
  fills: (Named & {
    file: { name: string; mime: string; size: number; width?: number; height?: number }
    offset: number
    data: string
    args: Record<string, unknown>
    gets?: Record<string, unknown>
    invalid?: true
  })[]
  pieces: (Named & { size: number; offset: number; valid: boolean; count?: number; first?: Piece; last?: Piece })[]
  turns: (Named & {
    size: number
    offset: number
    waited: number
    took: number[]
    begin: number[]
    sent: number
    ended: boolean
  })[]
}

const isControl = (letter: string) => {
  const code = letter.codePointAt(0) as number
  return code < 32 || (code >= 127 && code < 160)
}

it('is made with the limits of the catalogue', () => {
  const numbers = Object.entries(rules).filter(([, v]) => typeof v === 'number')
  expect(numbers.length).toBe(5)
  expect(LIMITS).toMatchObject(Object.fromEntries(numbers))
})

describe('files.json: names', () => {
  it('never tells a path, a control character nor more than 255 characters', () => {
    for (const { name, told } of vectors.names) {
      const letters = [...told]
      expect(told, name).not.toMatch(/[/\\]/)
      expect(letters.filter(isControl), name).toEqual([])
      expect(letters.length, name).toBeGreaterThan(0)
      expect(letters.length, name).toBeLessThanOrEqual(255)
      // No half of a character is left where it was cut.
      expect(told, name).not.toMatch(/\p{Cs}/u)
    }
  })

  it('leaves the rest of a name as it is, and its ending when it is cut', () => {
    const called = vectors.names.filter((n) => n.at === undefined)
    expect(called.filter((n) => [...n.told].length === 255).length).toBeGreaterThan(8)
    for (const { name, given, told } of called) {
      const seen = [...(given as string)].filter((letter) => !isControl(letter)).join('')
      const own = seen.split(/[/\\]/).at(-1) as string
      if ([...own].length <= 255) expect(told, name).toBe(own)
      else expect([...told].length, name).toBe(255)
      const dot = own.lastIndexOf('.')
      const after = own.length - dot - 1
      if (dot > 0 && after >= 1 && after <= 15 && !own.slice(dot).includes(' ')) {
        expect(told.endsWith(own.slice(dot)), name).toBe(true)
        expect(own.startsWith(told.slice(0, -after - 1)), name).toBe(true)
      } else expect(own.startsWith(told), name).toBe(true)
    }
  })

  it('gives no name that it makes to two files of a pick', () => {
    const after = vectors.names.filter((n) => n.before)
    expect(after.length).toBeGreaterThan(3)
    for (const { name, at, before, told } of after) expect(before?.includes(told), name).toBe(at === undefined)
  })

  it('names what has no name by what it is and when it was chosen', () => {
    const nameless = vectors.names.filter((n) => n.at !== undefined)
    expect(nameless.length).toBeGreaterThan(10)
    for (const { name, mime, at, told } of nameless) {
      const kind = mime.startsWith('image/') ? 'Photo' : mime.startsWith('video/') ? 'Video' : 'File'
      const when = `${kind} ${at?.slice(0, 10)} at ${at?.slice(11).split(':').join('.')}`
      expect(told.startsWith(when), name).toBe(true)
      expect(told.slice(when.length), name).toMatch(/^( \(\d\))?(\.[a-z0-9]{2,4})?$/)
    }
  })
})

describe('files.json: types and accept', () => {
  it('has a type in small letters, without parameters, for each', () => {
    for (const { name, mime } of vectors.types) expect(mime, name).toMatch(/^[a-z]+\/[a-z.+-]+$/)
    const nobody = vectors.types.filter((t) => t.mime === 'application/octet-stream')
    expect(nobody.every((t) => !t.ending)).toBe(true)
  })

  it('takes what one of the entries says', () => {
    for (const { name, accept, valid, files = [] } of vectors.accepts) {
      if (!valid) {
        expect(files, name).toEqual([])
        continue
      }
      expect(files.length, name).toBeGreaterThan(0)
      const entries = (accept as string[] | null) ?? []
      for (const file of files) {
        const kind = file.mime.split('/')[0]
        const said = [`${kind}/*`, file.mime]
        const parts = file.name.toLowerCase().split('.')
        for (let i = 1; i < parts.length; i++) said.push(`.${parts.slice(i).join('.')}`)
        const fits = !entries.length || entries.some((entry) => said.includes(entry.toLowerCase()))
        expect(file.fits, `${name}: ${file.name}, ${file.mime}`).toBe(fits)
      }
    }
    expect(vectors.accepts.filter((a) => !a.valid).length).toBeGreaterThan(15)
  })

  it('always offers Files, and Camera only for what it makes', () => {
    for (const { name, ways, takes } of vectors.ways) {
      expect(ways, name).toEqual(['photos', 'camera', 'files'].filter((way) => ways.includes(way)))
      expect(ways.at(-1), name).toBe('files')
      expect(ways.includes('camera'), name).toBe(takes !== undefined)
      if (takes) expect(ways, name).toContain('photos')
    }
  })
})

describe('files.json: picks', () => {
  it('says something of each file that was chosen, once, or quota of all', () => {
    for (const { name, chosen, files, refused, quota } of vectors.picks) {
      if (quota) {
        expect([files, refused], name).toEqual([undefined, undefined])
        continue
      }
      const told = [...(files ?? []).map((i) => chosen[i].name), ...(refused ?? []).map((r) => r.name)]
      expect([...told].sort(), name).toEqual(chosen.map((c) => c.name).sort())
      expect(files, name).toEqual([...(files ?? [])].sort((a, b) => a - b))
    }
  })

  it('takes no more than was asked for, and nothing larger or closed', () => {
    for (const { name, max, maxBytes, kept, chosen, files = [] } of vectors.picks) {
      expect(files.length, name).toBeLessThanOrEqual(Math.min(20, Math.max(1, max ?? 1)))
      for (const i of files) {
        expect(chosen[i].size, name).toBeLessThanOrEqual(Math.max(1, maxBytes ?? LIMITS.maxFileBytes))
        expect(chosen[i].size, name).toBeLessThanOrEqual(LIMITS.maxFileBytes)
        expect(chosen[i].opens, name).not.toBe(false)
      }
      const bytes = files.reduce((sum, i) => sum + chosen[i].size, kept?.bytes ?? 0)
      if (files.length) expect(bytes, name).toBeLessThanOrEqual(LIMITS.maxFilesKeptBytes)
      if (files.length) expect(files.length + (kept?.files ?? 0), name).toBeLessThanOrEqual(LIMITS.maxFilesKept)
    }
  })

  it('has each reason, in the order of the checks', () => {
    const order = catalog.enums.fileRefused
    const seen = new Set(vectors.picks.flatMap((p) => p.refused ?? []).map((r) => r.why))
    expect(seen).toEqual(new Set(order))
    // A file with more than one thing wrong gets the first of them.
    for (const { name, max = 1, maxBytes = LIMITS.maxFileBytes, chosen, refused = [] } of vectors.picks) {
      for (const { name: called, why } of refused) {
        const at = chosen.findIndex((c) => c.name === called)
        const wrong = [
          at >= Math.min(20, Math.max(1, max)) && 'too_many',
          chosen[at].size > Math.min(maxBytes, LIMITS.maxFileBytes) && 'too_big',
          chosen[at].opens === false && 'unreadable',
        ].filter(Boolean)
        if (why === 'type') expect(wrong, name).not.toContain('too_many')
        else expect(why, name).toBe(wrong[0])
      }
    }
  })
})

describe('files.json: fills', () => {
  const MARKS = ['data', 'offset', 'more', 'last', 'name', 'mime', 'size', 'width', 'height'].map((m) => `$${m}`)
  const strings = (v: unknown): string[] =>
    typeof v === 'string' ? [v] : v && typeof v === 'object' ? Object.values(v).flatMap(strings) : []

  it('puts a piece in once, and refuses args that ask for more', () => {
    for (const { name, args, gets, invalid } of vectors.fills) {
      expect(strings(args).filter((s) => s === '$data').length > 1, name).toBe(invalid === true)
      expect(gets === undefined, name).toBe(invalid === true)
    }
    expect(vectors.fills.filter((f) => f.invalid).length).toBeGreaterThan(1)
  })

  it('leaves no placeholder but in what was put in', () => {
    for (const { name, file, args, gets, invalid } of vectors.fills) {
      if (invalid) continue
      const left = strings(gets).filter((s) => MARKS.includes(s))
      expect(
        left.every((s) => s === file.name),
        name,
      ).toBe(true)
      expect(strings(args).length, name).toBeGreaterThanOrEqual(strings(gets).length)
    }
  })

  it('has every placeholder there is in the catalogue, and no other', () => {
    const used = new Set(vectors.fills.flatMap((f) => strings(f.args)).filter((s) => MARKS.includes(s)))
    expect([...used].sort()).toEqual([...MARKS].sort())
    const said = new Set([...catalog.media.pieces.matchAll(/\$[a-z]+/g)].map(([mark]) => mark))
    expect([...said].sort()).toEqual([...MARKS].sort())
  })
})

describe('files.json: pieces and turns', () => {
  const PIECE = LIMITS.fileChunkBytes

  it('covers a file from the offset to its end, once', () => {
    for (const { name, size, offset, valid, count, first, last } of vectors.pieces) {
      expect(valid, name).toBe(offset === 0 || (offset > 0 && offset < size))
      if (!valid || !count || !first || !last) continue
      expect(first[0], name).toBe(offset)
      expect(last[0], name).toBe(offset + (count - 1) * PIECE)
      expect(last[0] + last[1], name).toBe(size)
      if (count > 1) expect(first[1], name).toBe(PIECE)
      if (size) expect(last[1], name).toBeGreaterThan(0)
      expect(last[1], name).toBeLessThanOrEqual(PIECE)
    }
    expect(vectors.pieces.map((p) => p.size)).toEqual(
      expect.arrayContaining([0, 1, PIECE, PIECE + 1, LIMITS.maxFileBytes]),
    )
  })

  it('sends one piece at least, and none that a second or more after the request would begin', () => {
    for (const { name, size, offset, waited, took, begin, sent, ended } of vectors.turns) {
      expect(begin.length, name).toBeGreaterThan(0)
      expect(begin, name).toEqual(begin.map((_, i) => offset + i * PIECE))
      const at = (n: number) => took.slice(0, n).reduce((sum, ms) => sum + ms, waited)
      for (let i = 1; i < begin.length; i++) expect(at(i), name).toBeLessThan(1000)
      if (!ended) expect(at(begin.length), name).toBeGreaterThanOrEqual(1000)
      expect(sent, name).toBe(Math.min(size, offset + begin.length * PIECE))
      expect(ended, name).toBe(sent === size)
      expect(took.length, name).toBeGreaterThanOrEqual(begin.length)
    }
  })
})

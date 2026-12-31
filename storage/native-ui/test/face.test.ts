/** What the first bytes of a file say on its face. */
import { readFileSync } from 'node:fs'
import { crc32, inflateSync } from 'node:zlib'
import { describe, expect, it } from 'vitest'
import { across, BAR, colour, cutLines, faceOf, SHADE } from '../src/face'

describe('a page', () => {
  it('is its first heading large, and its words without their marks', () => {
    const face = faceOf(
      'week.md',
      null,
      '# Week **52**\n\nAna brings the [cards](x.md).\n\n## Left\n\n- One\n| a |\n|---|\n',
    )
    expect(face).toEqual({ head: 'Week 52', text: 'Ana brings the cards.\n\nLeft\n\n•  One' })
  })

  it('without a heading is its text', () => {
    expect(faceOf('a.md', null, 'Bring the ladder.\n\n# Later\n')).toEqual({
      head: '',
      text: 'Bring the ladder.\n\nLater',
    })
  })
})

describe('a table', () => {
  const bars = (text: string, key = 'a.csv') =>
    faceOf(key, null, text).bars?.map((b) => [b.word, b.value, b.share] as const)

  it('is six rows as bars when words stand beside numbers', () => {
    const rows = ['city,orders', ...[412, 286, 164, 131, 97, 54, 12].map((n, i) => `town ${i},${n}`)]
    expect(bars(rows.join('\n'))).toEqual([
      ['town 0', '412', 1],
      ['town 1', '286', 0.69],
      ['town 2', '164', 0.4],
      ['town 3', '131', 0.32],
      ['town 4', '97', 0.24],
      ['town 5', '54', 0.13],
    ])
  })

  it('reads a quoted cell, a number with its thousands, and tabs', () => {
    expect(bars('who,left\n"Quay, the ""old"" one","1,204"\nAna,602\n')).toEqual([
      ['Quay, the "old" one', '1,204', 1],
      ['Ana', '602', 0.5],
    ])
    expect(bars('who\tleft\nLeo\t3\n', 'a.tsv')).toEqual([['Leo', '3', 1]])
  })

  it('is its first rows in columns when nothing can be compared', () => {
    expect(faceOf('a.csv', null, 'size,paper\n30x40,matte\nA3,satin\n')).toEqual({
      code: 'size   paper\n30x40  matte\nA3     satin',
    })
    expect(faceOf('a.csv', null, 'n,left\nx,-4\n').bars).toBeUndefined()
    expect(faceOf('a.csv', null, '')).toEqual({ code: '' })
  })
})

describe('a log', () => {
  it('is its last lines, without the one cut at the start of what was read', () => {
    const lines = Array.from({ length: 40 }, (_, i) => `08:${i} ok`)
    expect(faceOf('a.log', null, `${lines.join('\n')}\n`, false).code).toBe(lines.slice(-24).join('\n'))
    expect(faceOf('a.log', null, 'half a li\n08:01 ok\n', false).code).toBe('08:01 ok')
    expect(faceOf('a.log', null, 'one\n', true).code).toBe('one')
  })
})

describe('code', () => {
  it('keeps its lines, each cut where the piece ends', () => {
    expect(cutLines(faceOf('a.rs', null, 'fn main() {\n\tleft();\n}\n').code as string, 6)).toBe('fn mai\n  left\n}')
  })
})

describe('a colour', () => {
  const read = (url: string) => {
    const png = Buffer.from(url.split(',')[1], 'base64')
    const parts: Record<string, Buffer> = {}
    for (let at = 8; at < png.length; ) {
      const size = png.readUInt32BE(at)
      const kind = png.toString('latin1', at + 4, at + 8)
      expect(png.readUInt32BE(at + 8 + size), kind).toBe(crc32(png.subarray(at + 4, at + 8 + size)))
      parts[kind] = png.subarray(at + 8, at + 8 + size)
      at += size + 12
    }
    expect(inflateSync(parts.IDAT).every((b) => b === 0)).toBe(true)
    return `#${parts.PLTE.toString('hex').toUpperCase()}${parts.tRNS ? `/${parts.tRNS[0]}` : ''}`
  }

  it('is a whole picture of the colour the wall’s contract gives its kind', () => {
    const { faces } = JSON.parse(readFileSync(new URL('./vectors/faces.json', import.meta.url), 'utf8'))
    for (const [kind, face] of Object.entries<{ back: string }>(faces))
      expect(read(colour(kind as never)), kind).toBe(face.back)
    expect(read(colour('label'))).toBe('#0A0A0A')
    expect(read(BAR)).toBe(faces.table.bar)
    expect(read(SHADE)).toBe('#0A0A0A/158')
  })
})

describe('how wide words are', () => {
  it('is more than they are, by little', () => {
    // In dp, counted in pictures of the desktop, each with the size of its role.
    for (const [words, size, is] of [
      ['kyoto.jpg', 14, 61],
      ['acme-media', 17, 98],
      ['reports', 17, 55],
      ['brand-kit', 17, 71],
    ] as const) {
      expect(across(words, size), words).toBeGreaterThanOrEqual(is)
      expect(across(words, size), words).toBeLessThan(is * 1.15)
    }
  })
})

/**
 * What stands for a file on the wall: its kind's colour with its ending large and its name, or what its first bytes say.
 * The catalogue paints no colour of a script's own, so a colour here is a picture of 256 equal dots a side, stretched:
 * of one dot alone, the desktop draws the pictures that lie beside it in its memory as well. Of the two inks
 * only the dark one is right in both themes (a Band's); the light one is the theme's, dark in the light theme.
 */
import { type Kind, kindOf, nameOf } from './kinds'
import { grouped } from './words'

const DOT = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAQAAAAEAAQMAAABmvDolAAAAA1BM'
const REST = 'AAAAH0lEQVR42u3BAQ0AAADCoPdPbQ43oAAAAAAAAAAAvg0hAAABYOSdlwAAAABJRU5ErkJggg=='
/** The colours of the contract's faces.json, each the palette of a PNG of one colour. */
const COLOURS: Record<Exclude<Kind, 'drawing'> | 'label', string> = {
  picture: 'VEULH0uHe0S9',
  video: 'VEVbGzKmcmaR',
  audio: 'VEX1ix9BCsCU',
  document: 'VEX///+nxBvI',
  markdown: 'VEX///+nxBvI',
  table: 'VEUPOy5MQpgQ',
  code: 'VEUfGDb9odRX',
  log: 'VEUOERYK6YaR',
  text: 'VEXz7+aAd1g9',
  archive: 'VEXZoFt3nAfw',
  other: 'VEW5jP/XwcCP',
  label: 'VEUKCgqw17mY',
}
export const colour = (of: Kind | 'label') => DOT + COLOURS[of === 'drawing' ? 'picture' : of] + REST
/** The bars of a table, #46C66E, and what darkens the first file of a folded run, #0A0A0A at 62%. */
export const BAR = `${DOT}VEVGxm7kx/A/${REST}`
export const SHADE =
  'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAQAAAAEAAQMAAABmvDolAAAAA1BMVEUKCgqw17mYAAAAAXRSTlOeV1FmJQAAAB9JREFUeNrtwQENAAAAwqD3T20ON6AAAAAAAAAAAL4NIQAAAWDknZcAAAAASUVORK5CYII='

const DARK: readonly Kind[] = ['audio', 'document', 'markdown', 'text', 'archive', 'other']
/** The ink of the kind's face is dark. */
export const darkInk = (kind: Kind) => DARK.includes(kind)

/** How much of a file its face reads; a log's is its end. */
export const READS: Partial<Record<Kind, number>> = {
  markdown: 4096,
  text: 4096,
  code: 4096,
  drawing: 4096,
  log: 4096,
  table: 16_384,
}

export interface Bar {
  on: boolean
  word: string
  value: string
  /** Of the largest: 0.02 to 1. */
  share: number
  rest: number
}
/** What was read of a file, as its face shows it. */
export interface Face {
  head?: string
  text?: string
  code?: string
  bars?: Bar[]
}

const plain = (s: string) =>
  s
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/(\*\*|__|`)(.+?)\1/g, '$2')
    .trim()

function page(text: string): Face {
  let head = ''
  const out: string[] = []
  for (const line of text.split(/\r?\n/)) {
    if (/^(\||```|---|:::)/.test(line)) continue
    const title = /^#{1,6}\s+(.*)/.exec(line)
    if (title && !head && !out.some(Boolean)) head = plain(title[1])
    else {
      const said = plain(title ? title[1] : line.replace(/^\s*[-*+]\s+/, '•  '))
      if (said || out[out.length - 1]) out.push(said)
    }
  }
  return { head, text: out.join('\n').trim() }
}

/** The cells of the first rows; a quoted cell may have the separator in it. */
function rowsOf(text: string, by: string, most: number): string[][] {
  const rows: string[][] = [[]]
  let cell = ''
  let quoted = false
  for (let i = 0; i < text.length && rows.length <= most; i++) {
    const c = text[i]
    if (quoted) {
      if (c !== '"') cell += c
      else if (text[i + 1] === '"') cell += text[++i]
      else quoted = false
    } else if (c === '"' && !cell) quoted = true
    else if (c === by || c === '\n') {
      rows[rows.length - 1].push(cell.trim())
      cell = ''
      if (c === '\n') rows.push([])
    } else cell += c
  }
  if (cell) rows[rows.length - 1].push(cell.trim())
  return rows.filter((r) => r.some(Boolean)).slice(0, most)
}

const number = (s: string | undefined) => (s && /^-?[\d,]*\.?\d+$/.test(s) ? Number(s.replace(/,/g, '')) : Number.NaN)

/** Bars only for a column of words beside one of numbers; any other table is its first rows. */
function table(text: string, tabs: boolean): Face {
  const rows = rowsOf(text, tabs ? '\t' : ',', 14)
  const body = rows.slice(1, 7)
  const wide = rows[0]?.length ?? 0
  const every = (is: (cell: string | undefined) => boolean) =>
    Array.from({ length: wide }, (_, i) => i).filter((i) => body.length > 0 && body.every((r) => is(r[i])))
  const words = every((c) => !!c && Number.isNaN(number(c)))[0]
  const numbers = every((c) => number(c) >= 0)[0]
  if (words !== undefined && numbers !== undefined) {
    const most = Math.max(...body.map((r) => number(r[numbers])))
    const share = (r: string[]) => (most > 0 ? Math.max(0.02, number(r[numbers]) / most) : 0.02)
    return {
      bars: body.map((r) => ({
        on: true,
        word: r[words],
        value: r[numbers],
        share: Math.round(share(r) * 100) / 100,
        rest: Math.round((1.001 - share(r)) * 100) / 100,
      })),
    }
  }
  const across = Array.from({ length: wide }, (_, i) => Math.min(14, Math.max(...rows.map((r) => (r[i] ?? '').length))))
  return { code: rows.map((r) => across.map((w, i) => (r[i] ?? '').slice(0, w).padEnd(w)).join('  ')).join('\n') }
}

/** What the bytes that were read say. `whole` is false when they start in the middle of the file. */
export function faceOf(key: string, type: string | null | undefined, text: string, whole = true): Face {
  const kind = kindOf(key, type)
  if (kind === 'markdown') return page(text)
  if (kind === 'text') return { text: text.trim().slice(0, 1200) }
  if (kind === 'table') return table(text, /\.(tsv|tab)$/i.test(nameOf(key)))
  const lines = text.replace(/\s+$/, '').split('\n')
  if (kind === 'log') return { code: (whole ? lines : lines.slice(1)).slice(-24).join('\n') }
  return { code: lines.slice(0, 40).join('\n') }
}

/** Each line cut to `most` characters: a Text would fold it. */
export const cutLines = (code: string, most: number) =>
  code
    .split('\n')
    .map((l) => l.replace(/\t/g, '  ').slice(0, most))
    .join('\n')

/** How wide words are, about: nothing tells a script, and a label's ground has to have a width. */
export function across(text: string, size: number): number {
  let em = 0
  for (const c of text)
    em += /[iljtfrI.,:;'|!()[\] -]/.test(c) ? 0.33 : /[mwMW@%]/.test(c) ? 0.88 : /[A-Z]/.test(c) ? 0.68 : 0.58
  return Math.ceil(em * size)
}

export const NO_BAR: Bar = { on: false, word: '', value: '', share: 0.5, rest: 0.5 }
export const more = (files: number) => `+${grouped(files)}`

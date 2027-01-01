/**
 * What a Face shows (catalogue 12, `face` in catalog.json), in plain JS: the kind a name and a type say, how much of the
 * file is read, and what the face makes of it. The iii apps have their own; this is the reference their test vectors are
 * worked out with (vectors/face.json). A script never runs any of it: the host reads the file and draws the face.
 */
import { readFileSync } from 'node:fs'

const { face } = JSON.parse(readFileSync(new URL('../catalog.json', import.meta.url), 'utf8'))

/** Each kind's `{back, ink}`, and `bar` for a table: the same in both themes. */
export const COLORS = face.colors
export const READS = face.reads

const KIND_OF = new Map(Object.entries(face.endings).flatMap(([kind, all]) => all.split(' ').map((e) => [e, kind])))

/** `png` of `kyoto.PNG`; '' without one, and for a name that is only an ending (`.env`). */
export function endingOf(name) {
  const at = name.lastIndexOf('.')
  return at > 0 && at < name.length - 1 ? name.slice(at + 1).toLowerCase() : ''
}

export function kindOf(name, mime) {
  const said = (mime ?? '').split(';')[0].trim().toLowerCase()
  if (said === 'image/svg+xml') return 'drawing'
  for (const [start, kind] of [
    ['image/', 'picture'],
    ['video/', 'video'],
    ['audio/', 'audio'],
  ])
    if (said.startsWith(start)) return kind
  return KIND_OF.get(endingOf(name)) ?? (said.startsWith('text/') ? 'text' : 'other')
}

/** Whether a name says that its file may hold keys or passwords (`face.secretNames`): by its last part, in any case. */
export function isSecretName(name) {
  const last = name.split(/[/\\]/).pop().toLowerCase()
  return face.secretNames.some((p) => {
    if (p.startsWith('*')) return last.endsWith(p.slice(1))
    return p.endsWith('*') ? last.startsWith(p.slice(0, -1)) : last === p
  })
}

/**
 * Whether nothing of a file may be read for its face (`face.secret`): its name says so, or what its payload calls it,
 * which a page can't hide by giving it another name.
 */
export function isSecret(name, payload) {
  const said = ['key', 'path', 'name'].map((k) => payload?.[k])
  return [name, ...said].some((s) => typeof s === 'string' && isSecretName(s))
}

const plain = (s) =>
  s
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/(\*\*|__|`)(.+?)\1/g, '$2')
    .trim()

/** A page of Markdown: its first heading, when nothing stands before it, and the words after it without their marks. */
function page(text) {
  let head = ''
  const out = []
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
function rowsOf(text, by, most) {
  const rows = [[]]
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

const number = (s) => (s && /^-?[\d,]*\.?\d+$/.test(s) ? Number(s.replace(/,/g, '')) : Number.NaN)

/** Bars only for a column of words beside one of numbers, none below zero; any other table is its first rows. */
function table(text, by) {
  const rows = rowsOf(text, by, 14)
  const body = rows.slice(1, 7)
  const wide = rows[0]?.length ?? 0
  const every = (is) =>
    Array.from({ length: wide }, (_, i) => i).filter((i) => body.length > 0 && body.every((r) => is(r[i])))
  const words = every((c) => !!c && Number.isNaN(number(c)))[0]
  const numbers = every((c) => number(c) >= 0)[0]
  if (words === undefined || numbers === undefined) return { rows }
  const most = Math.max(...body.map((r) => number(r[numbers])))
  const share = (r) => (most > 0 ? Math.max(0.02, number(r[numbers]) / most) : 0.02)
  return {
    bars: body.map((r) => ({ word: r[words], value: r[numbers], share: Math.round(share(r) * 100) / 100 })),
  }
}

/** The scalars at the ends of a JSON value, in its order. */
function* leaves(v) {
  if (v !== null && typeof v === 'object') for (const e of Object.values(v)) yield* leaves(e)
  else yield v
}

/** A palette: JSON that was read whole, with at least three colours, which are at least half of what it says. */
function strips(text) {
  let value
  try {
    value = JSON.parse(text)
  } catch {
    return null
  }
  const all = [...leaves(value)]
  const colors = all.filter((v) => typeof v === 'string' && /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.test(v))
  const long = (c) => (c.length === 4 ? `#${[...c.slice(1)].map((d) => d + d).join('')}` : c).toUpperCase()
  const each = [...new Set(colors.map(long))]
  return each.length >= 3 && colors.length * 2 >= all.length ? each.slice(0, 8) : null
}

/**
 * What the bytes that were read say, as text. `start`: they are the file's first ones; `end`: its last ones too. Of what
 * it gives a face draws as much as it has room for.
 */
export function faceOf(name, mime, text, { start = true, end = true } = {}) {
  const kind = kindOf(name, mime)
  if (kind === 'markdown') return page(text)
  if (kind === 'text') return { text: text.trim().slice(0, 1200) }
  if (kind === 'table') return table(text, /^(tsv|tab)$/.test(endingOf(name)) ? '\t' : ',')
  const lines = text.replace(/\s+$/, '').split(/\r?\n/)
  if (kind === 'log') return { code: (start ? lines : lines.slice(1)).slice(-24) }
  const colors = kind === 'code' && start && end ? strips(text) : null
  return colors ? { strips: colors } : { code: lines.slice(0, 40) }
}

// ── the wave of a sound ─────────────────────────────────────────────────────

const text4 = (b, at) => String.fromCharCode(...b.subarray(at, at + 4))
const u32le = (b, at) => (b[at] | (b[at + 1] << 8) | (b[at + 2] << 16) | (b[at + 3] << 24)) >>> 0
const u32be = (b, at) => ((b[at] << 24) | (b[at + 1] << 16) | (b[at + 2] << 8) | b[at + 3]) >>> 0

/** The first bytes of a WAV: where its samples are and what they are; null for anything else. */
function wavOf(b, size) {
  if (text4(b, 0) !== 'RIFF' || text4(b, 8) !== 'WAVE') return null
  let of = null
  for (let at = 12; at + 8 <= b.length; ) {
    const [id, long] = [text4(b, at), u32le(b, at + 4)]
    if (id === 'fmt ' && at + 24 <= b.length) {
      const d = at + 8
      let format = b[d] | (b[d + 1] << 8)
      if (format === 0xfffe && d + 26 <= b.length) format = b[d + 24] | (b[d + 25] << 8)
      of = { format, second: u32le(b, d + 8), block: b[d + 12] | (b[d + 13] << 8), bits: b[d + 14] | (b[d + 15] << 8) }
    }
    if (id === 'data') {
      const known =
        of && ((of.format === 1 && [8, 16, 24, 32].includes(of.bits)) || (of.format === 3 && of.bits === 32))
      if (!known || !of.block || !of.second) return null
      const from = at + 8
      const to = Math.min(size, from + (long || size))
      return { kind: 'wav', ...of, from, to, seconds: (to - from) / of.second }
    }
    at += 8 + long + (long & 1)
  }
  return null
}

/** The loudest sample of a piece of a WAV, 0..1; the piece begins at a block. */
function loudestOf(b, of) {
  const each = of.bits / 8
  const view = new DataView(b.buffer, b.byteOffset, b.byteLength)
  let most = 0
  for (let at = 0; at + each <= b.length; at += each) {
    let v
    if (of.bits === 8) v = (b[at] - 128) / 128
    else if (of.bits === 16) v = view.getInt16(at, true) / 32768
    else if (of.bits === 24) v = ((b[at] << 8) | (b[at + 1] << 16) | (b[at + 2] << 24)) / 2147483648
    else v = of.format === 3 ? view.getFloat32(at, true) : view.getInt32(at, true) / 2147483648
    if (Math.abs(v) > most) most = Math.abs(v)
  }
  return Math.min(1, most)
}

const RATES = {
  1: [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320],
  2: [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160],
}
const SAMPLES = [44_100, 48_000, 32_000]

/** The frame of an MP3 (layer III) at `at`: how long it is, and what its side information says; null when none is there. */
function mp3Frame(b, at) {
  if (at + 40 > b.length || b[at] !== 0xff || (b[at + 1] & 0xe6) !== 0xe2) return null
  const version = (b[at + 1] >> 3) & 3
  const rate = b[at + 2] >> 4
  const hertz = (b[at + 2] >> 2) & 3
  if (version === 1 || rate === 0 || rate === 15 || hertz === 3) return null
  const one = version === 3
  const kbps = RATES[one ? 1 : 2][rate]
  const samples = SAMPLES[hertz] / (one ? 1 : version === 2 ? 2 : 4)
  const mono = b[at + 3] >> 6 === 3
  const long = Math.floor(((one ? 144_000 : 72_000) * kbps) / samples) + ((b[at + 2] >> 1) & 1)
  return { one, mono, kbps, long, each: (one ? 1152 : 576) / samples, side: at + 4 + (b[at + 1] & 1 ? 0 : 2) }
}

/**
 * How loud each frame of a piece of an MP3 is, about, without decoding it: the largest global gain of its granules, a
 * silent one 0. Only the frames whose next one is there too are taken: a sync word may be in the middle of anything.
 */
function gainsOf(b) {
  const out = []
  for (let at = 0; at < b.length; ) {
    const f = mp3Frame(b, at)
    if (!f || !mp3Frame(b, at + f.long)) {
      at++
      continue
    }
    const bits = (from, n) => {
      let v = 0
      for (let i = from; i < from + n; i++) v = v * 2 + ((b[f.side + (i >> 3)] >> (7 - (i & 7))) & 1)
      return v
    }
    const channels = f.mono ? 1 : 2
    const first = f.one ? 9 + (f.mono ? 5 : 3) + 4 * channels : 8 + (f.mono ? 1 : 2)
    const each = f.one ? 59 : 63
    let most = 0
    for (let g = 0; g < (f.one ? 2 : 1) * channels; g++) {
      const from = first + g * each
      if (bits(from, 12)) most = Math.max(most, 2 ** ((bits(from + 21, 8) - 210) / 4))
    }
    out.push(most)
    at += f.long
  }
  return out
}

/** Past the tag before the sound of an MP3: `[bytes]`; 0 with none. */
const tagOf = (b) =>
  String.fromCharCode(b[0], b[1], b[2]) === 'ID3'
    ? 10 + ((b[6] & 127) << 21) + ((b[7] & 127) << 14) + ((b[8] & 127) << 7) + (b[9] & 127)
    : 0

/**
 * Where the pieces of `face.sound` begin, evenly over `from..to`, and how long each is: not one over another, unless
 * that is too short to say anything. `block`: they begin and end on a multiple of it.
 */
function places(from, to, block = 1) {
  const { places: n, bytes } = READS.sound
  const down = (v) => Math.floor(v / block) * block
  const each = down(Math.min(bytes, Math.max(1500, (to - from) / n)))
  const room = Math.max(0, to - from - each)
  return Array.from({ length: n }, (_, i) => [from + down((room * i) / (n - 1)), each])
}

/** Each place's share of the loudest, two bars a place: 0.04 to 1. */
function barsOf(pieces) {
  const all = pieces.flatMap((p) => [p.slice(0, Math.ceil(p.length / 2)), p.slice(Math.ceil(p.length / 2))])
  const loud = all.map((half) => (half.length ? half.reduce((a, v) => a + v, 0) / half.length : 0))
  const most = Math.max(...loud)
  return most > 0 ? loud.map((v) => Math.round(Math.max(0.04, v / most) * 100) / 100) : null
}

/**
 * The wave of a WAV or an MP3 and how long it is, of a few pieces of it; null when it is neither, which is a title face.
 * `read(offset, length)` gives the bytes there.
 */
export function waveOf(read, size) {
  const { bytes } = READS.sound
  const head = read(0, bytes)
  if (head.length < 44) return null
  const wav = wavOf(head, size)
  if (wav) {
    const loud = places(wav.from, wav.to, wav.block).map(([at, each]) => {
      const b = read(at, Math.min(each, wav.to - at))
      // Several blocks to a value, as an MP3's frames are.
      const step = Math.max(wav.block, Math.floor(each / 16 / wav.block) * wav.block)
      return Array.from({ length: Math.ceil(b.length / step) }, (_, i) =>
        loudestOf(b.subarray(i * step, (i + 1) * step), wav),
      )
    })
    return { seconds: Math.round(wav.seconds), bars: barsOf(loud) }
  }
  const from = tagOf(head)
  if (from >= size) return null
  const start = from ? read(from, bytes) : head
  let first = null
  let at = 0
  for (; at < start.length && !first; at++) {
    const f = mp3Frame(start, at)
    if (f && mp3Frame(start, at + f.long)) first = f
  }
  if (!first) return null
  // Its own count of frames when it has one (Xing, Info); else as if all of it were at this rate.
  const xing = first.side + (first.one ? (first.mono ? 17 : 32) : first.mono ? 9 : 17)
  const counted = /^(Xing|Info)$/.test(text4(start, xing)) && start[xing + 7] & 1 ? u32be(start, xing + 8) : 0
  const seconds = counted ? counted * first.each : ((size - from) * 8) / (first.kbps * 1000)
  const loud = places(from, size).map(([p, each]) => gainsOf(read(p, Math.min(each, size - p))))
  return { seconds: Math.round(seconds), bars: barsOf(loud) }
}

/** "3:12", "1:02:07". */
export function lengthOf(seconds) {
  const s = Math.max(0, Math.round(seconds))
  const two = (n) => String(n).padStart(2, '0')
  const [h, m] = [Math.floor(s / 3600), Math.floor(s / 60) % 60]
  return h ? `${h}:${two(m)}:${two(s % 60)}` : `${m}:${two(s % 60)}`
}

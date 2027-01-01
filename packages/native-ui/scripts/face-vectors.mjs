/**
 * vectors/face.json and vectors/mosaic.json (gen-vectors.mjs says what each list holds): what a FileFace makes of a file and
 * where a Mosaic puts its pieces, worked out by src/face.mjs and src/mosaic.mjs, and the cases.
 */
import { faceOf, isSecret, kindOf, lengthOf, READS, waveOf } from '../src/face.mjs'
import * as mosaic from '../src/mosaic.mjs'

const KINDS = [
  ['a picture by its ending', 'kyoto.png', null],
  ['an ending in capitals', 'KYOTO.PNG', null],
  ['the type wins over the ending', 'kyoto.bin', 'image/webp'],
  ['a drawing by its type', 'mark', 'image/svg+xml; charset=utf-8'],
  ['a drawing by its ending', 'mark.svg', null],
  ['a type that says nothing', 'left.csv', 'application/octet-stream'],
  ['a type of text, and an ending nobody knows', 'notes.acme', 'text/plain'],
  ['a type of text, and an ending', 'left.rs', 'text/plain'],
  ['a sound', 'harbour.mp3', null],
  ['a film', 'sunrise.mov', 'video/quicktime'],
  ['a name that is only an ending', '.env', null],
  ['a name that ends with its dot', 'week 52.', null],
  ['two endings', 'week-52.tar.gz', null],
  ['nothing known', 'quay', null],
]

/** Each case: what it is, the name prop, and the payload of `file` or of a picture. `SECRET` all are, `READ` none is. */
const SECRET = [
  ['only an ending', '.env'],
  ['in capitals', '.ENV'],
  ['one of its kind', '.env.local'],
  ['a name before it', 'prod.env'],
  ['a key of SSH', 'id_rsa'],
  ['called a text', 'id_rsa.txt'],
  ['called a picture, in capitals', 'ID_ED25519.PNG'],
  ['the half that is public too', 'id_rsa.pub'],
  ['a certificate', 'server.pem'],
  ['a key', 'tls.KEY'],
  ['a talk of Keynote, which ends as a key does', 'keynote.key'],
  ['a name, whole', 'credentials'],
  ['a JSON', 'credentials.json'],
  ['a JSON in capitals', 'CREDENTIALS.JSON'],
  ['one that starts so', 'kubeconfig.yaml'],
  ['a copy of a database', 'prod.dump'],
  ['in a folder', 'acme/site/.env'],
  ['in a folder of another system', 'acme\\site\\.env'],
  ['the payload has the key', 'Notes.txt', { bucket: 'acme-media', key: 'acme/id_rsa.txt' }],
  ['the payload has the path', 'Notes.txt', { path: 'C:\\acme\\server.pem' }],
  ['the payload has the name', 'Notes.txt', { id: 7, name: '.env.local' }],
]
const READ = [
  ['a word that starts so', 'environment.md'],
  ['without its dot', 'env'],
  ['another tool', '.envrc'],
  ['a note about it', 'prod.env.md'],
  ['a key, and an ending after it', 'keynote.key.txt'],
  ['another ending', 'credentials.yaml'],
  ['a name that only has it in the middle', 'service-accounts.pdf'],
  ['the folder is called so, the file is not', 'credentials/week.txt'],
  ['a folder that ends so', 'acme.env/week.txt'],
  ['the payload says other things', 'week.txt', { bucket: 'credentials', key: 'acme/week.txt', note: '.env' }],
  ['the payload says no words', 'week.txt', { key: 7, path: null, name: ['.env'] }],
]

const log = (n) =>
  Array.from({ length: n }, (_, i) => `08:${String(i + 10).padStart(2, '0')}:04 line ${i + 1}\n`).join('')
const palette = '{\n  "ink": "#1C3A5E",\n  "sea": "#3c6e8f",\n  "sun": "#F4785B",\n  "sky": "#fc0"\n}\n'

const FACES = [
  [
    'a page: its first heading, then its words without their marks',
    'week-52.md',
    '# Week **52**\n\nThe market opens on [Tuesday](x.md).\n\n## Left\n\n- Frame the four large ones\n* `Ask` Leo\n\n| a | b |\n|---|---|\n',
  ],
  ['a page without a heading at its start', 'a.md', 'Bring the ladder.\n\n# Later\n\nAsk Leo.\n'],
  ['a text, as it is', 'idea.txt', 'Only postcards,\nfloor to ceiling.\n'],
  [
    'a table: words beside numbers, the first six rows as bars',
    'orders.csv',
    'city,orders\nLisbon,412\nPorto,286\nBerlin,164\nLyon,131\nTurin,97\nGhent,54\nRiga,12\n',
  ],
  [
    'a quoted cell, and a number with its thousands',
    'left.csv',
    'who,left\n"Quay, the ""old"" one","1,204"\nAna,602\n',
  ],
  ['tabs', 'left.tsv', 'who\tleft\nLeo\t3\n'],
  ['a number below zero: no bars, its rows', 'cold.csv', 'town,degrees\nRiga,-4\nTurin,3\n'],
  ['a table with nothing to compare: its rows', 'stock.csv', 'size,paper\n30x40,matte\nA3,satin\n'],
  ['a log: its last 24 lines', 'app.log', log(30)],
  [
    'a log read from its middle: without the line that was cut',
    'app.log',
    'ine 1\n08:10:05 packed\n08:10:06 done\n',
    { start: false },
  ],
  ['code: its first lines', 'left.rs', 'use std::fmt;\n\nfn left() -> u32 {\n\t12\n}\n'],
  ['code with the ends of another system', 'left.ts', 'const a = 1\r\nconst b = 2\r\n'],
  ['a drawing: its first lines, never drawn', 'mark.svg', '<svg viewBox="0 0 8 8">\n<path d="M0 0h8"/>\n</svg>\n'],
  ['a palette', 'kyoto.json', palette],
  ['a palette that was read in part is code', 'kyoto.json', palette.slice(0, 60), { end: false }],
  [
    'a palette with names beside its colours, one of them twice',
    'kyoto.json',
    '[{"n":"ink","c":"#1c3a5e"},{"n":"sea","c":"#3C6E8F"},{"n":"sun","c":"#F4785B"},{"n":"dusk","c":"#1C3A5E"}]',
  ],
  ['nine colours: eight strips', 'grey.json', JSON.stringify(Array.from({ length: 9 }, (_, i) => `#${i}${i}${i}`))],
  [
    'colours among other things are no palette',
    'shop.json',
    '{"name":"Acme","open":true,"rooms":4,"ink":"#1C3A5E","sea":"#3C6E8F","sun":"#F4785B","at":"Quay 12"}',
  ],
]

/** A made-up WAV of 16 bits, one channel, 8 kHz: a tone whose loudness goes up and down. */
function wav(seconds, shape) {
  const n = seconds * 8000
  const b = new Uint8Array(44 + n * 2)
  const view = new DataView(b.buffer)
  const put = (at, s) => {
    for (let i = 0; i < s.length; i++) b[at + i] = s.charCodeAt(i)
  }
  put(0, 'RIFF')
  view.setUint32(4, b.length - 8, true)
  put(8, 'WAVEfmt ')
  view.setUint32(16, 16, true)
  view.setUint16(20, 1, true)
  view.setUint16(22, 1, true)
  view.setUint32(24, 8000, true)
  view.setUint32(28, 16_000, true)
  view.setUint16(32, 2, true)
  view.setUint16(34, 16, true)
  put(36, 'data')
  view.setUint32(40, n * 2, true)
  for (let i = 0; i < n; i++) view.setInt16(44 + i * 2, Math.round(shape(i / n) * (i % 8 < 4 ? 30_000 : -30_000)), true)
  return b
}

/**
 * The frames of an MP3 that nobody can play: 128 kbps, 44.1 kHz, joint stereo, each with a global gain and nothing
 * else. `tag`: that many bytes of an ID3 tag before them.
 */
function mp3(gains, tag = 0) {
  const long = 417
  const b = new Uint8Array(tag + gains.length * long)
  if (tag) b.set([0x49, 0x44, 0x33, 4, 0, 0, 0, 0, (tag - 10) >> 7, (tag - 10) & 127])
  gains.forEach((gain, i) => {
    const at = tag + i * long
    b.set([0xff, 0xfb, 0x90, 0x64], at)
    const put = (from, n, v) => {
      for (let k = 0; k < n; k++) if ((v >> (n - 1 - k)) & 1) b[at + 4 + ((from + k) >> 3)] |= 128 >> ((from + k) & 7)
    }
    for (let g = 0; g < 4; g++) {
      put(20 + g * 59, 12, gain ? 100 : 0)
      put(20 + g * 59 + 21, 8, gain)
    }
  })
  return b
}

const SHAPES = { hill: (t) => 0.1 + 0.9 * Math.sin(Math.PI * t), ramp: (t) => t, silence: () => 0 }
const gains = (n, of) => Array.from({ length: n }, (_, i) => Math.round(of(i / n)))
const SOUNDS = [
  ['a WAV that gets loud and quiet again', { seconds: 30, shape: 'hill' }],
  ['a WAV shorter than what is read of it', { seconds: 1, shape: 'ramp' }],
  ['silence has no bars', { seconds: 3, shape: 'silence' }],
  ['an MP3: the gain of its frames', { gains: gains(600, (t) => 170 + 30 * Math.sin(Math.PI * t)) }],
  ['an MP3 after a tag, its second half silent', { gains: gains(400, (t) => (t < 0.5 ? 190 : 0)), tag: 3000 }],
  ['neither: a title face', { fill: 7, size: 5000 }],
]

const bytesOf = (m) => {
  if (m.shape) return wav(m.seconds, SHAPES[m.shape])
  return m.gains ? mp3(m.gains, m.tag) : new Uint8Array(m.size).fill(m.fill)
}

/** `made` is all a test needs to make the same bytes: they would be a megabyte here. */
function soundCase([name, made]) {
  const bytes = bytesOf(made)
  const wave = waveOf((offset, length) => bytes.slice(offset, offset + length), bytes.length)
  return { name, made, size: bytes.length, wave }
}

const WALL_WIDE = {
  columns: 12,
  first: [
    [0, 0, 6, 5],
    [6, 0, 3, 3],
    [9, 0, 3, 3],
    [6, 3, 2, 2],
    [8, 3, 4, 2],
    [0, 5, 3, 3],
    [3, 5, 2, 3],
    [5, 5, 3, 3],
    [8, 5, 2, 3],
    [10, 5, 2, 3],
  ],
  rows: [
    [2, 3, 2, 3, 2],
    [3, 3, 3, 3],
  ],
  high: 3,
  row: { of: 8, min: 88 },
}
const WALL_NARROW = {
  columns: 6,
  first: [
    [0, 0, 6, 5],
    [0, 5, 3, 3],
    [3, 5, 3, 3],
    [0, 8, 2, 3],
    [2, 8, 4, 3],
  ],
  rows: [
    [3, 3],
    [4, 2],
    [3, 3],
    [2, 4],
  ],
  high: 3,
  row: { ratio: 0.98 },
  gap: 3,
}
const EVEN = { columns: 3, first: [], rows: [[1, 1, 1]], high: 1, row: { ratio: 1 }, gap: 2 }
const RULES = { wide: WALL_WIDE, narrow: WALL_NARROW, even: EVEN }

const PLACES = [
  ['none', 'wide', 0, 1240, 804],
  ['one, on a wide page', 'wide', 1, 1240, 804],
  ['fewer than the first ones', 'wide', 7, 1240, 804],
  ['a row with room to spare', 'wide', 12, 1240, 804],
  ['a row that is full, and one more', 'wide', 16, 1240, 804],
  ['a page too low for an eighth of it', 'wide', 5, 900, 480],
  ['a phone', 'narrow', 12, 390, 700],
  ['a phone, one', 'narrow', 1, 393, 700],
  ['squares', 'even', 5, 400, 300],
]

const WRONG = [
  ['a hole', { ...EVEN, first: [[0, 0, 2, 1]] }],
  [
    'an overlap',
    {
      ...EVEN,
      first: [
        [0, 0, 2, 1],
        [1, 0, 2, 1],
      ],
    },
  ],
  ['a place past the last column', { ...EVEN, first: [[2, 0, 2, 1]] }],
  ['a row that is too narrow', { ...EVEN, rows: [[1, 1]] }],
  ['no rows', { ...EVEN, rows: [] }],
  ['no columns', { ...EVEN, columns: 0 }],
  ['a height of nothing', { ...EVEN, row: {} }],
]

const HELD = [
  ['nothing new', [1, 2, 3], [1, 2, 3]],
  ['three before the first', [1, 2, 3], [9, 8, 7, 1, 2, 3]],
  ['older ones come after the last', [1, 2, 3], [1, 2, 3, 4, 5]],
  ['both', [1, 2, 3], [9, 1, 2, 3, 4]],
  ['one was written again and went up', [1, 2, 3, 4], [3, 1, 2, 4]],
  ['two went up, in another order', [1, 2, 3, 4, 5], [5, 3, 1, 2, 4]],
  ['one is gone', [1, 2, 3, 4], [1, 3, 4]],
  ['one is gone and one came', [1, 2, 3], [9, 1, 3]],
  ['one came in the middle', [1, 2, 3], [1, 9, 2, 3]],
  ['all are others', [1, 2, 3], [7, 8]],
  ['it was empty', [], [1, 2]],
]

export function faceVectors({ unique }) {
  return {
    kinds: unique(KINDS).map(([name, file, mime]) => ({ name, file, mime, kind: kindOf(file, mime) })),
    secrets: unique([...SECRET, ...READ]).map(([name, file, payload = null]) => ({
      name,
      file,
      payload,
      secret: isSecret(file, payload),
    })),
    faces: unique(FACES).map(([name, file, text, { start = true, end = true } = {}]) => ({
      name,
      file,
      text,
      start,
      end,
      says: faceOf(file, null, text, { start, end }),
    })),
    sounds: { reads: READS.sound, cases: unique(SOUNDS).map(soundCase) },
    lengths: [0, 7, 59.6, 192, 3600, 3727].map((seconds) => ({ seconds, says: lengthOf(seconds) })),
  }
}

export function mosaicVectors({ unique }) {
  return {
    rules: RULES,
    places: unique(PLACES).map(([name, rule, n, width, height]) => {
      const places = mosaic.placesOf(RULES[rule], n)
      const units = mosaic.unitsOf(RULES[rule], width, height)
      return { name, rule, n, width, height, places, bounds: places.map((p) => mosaic.boundsOf(RULES[rule], p, units)) }
    }),
    wrong: unique(WRONG).map(([name, rule]) => ({ name, rule, why: mosaic.wrongRule(rule) })),
    held: unique(HELD).map(([name, was, next]) => ({ name, was, next, ...mosaic.held(was, next) })),
  }
}

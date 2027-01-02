/**
 * vectors/rows.json, vectors/nearby.json and vectors/opens.json (gen-vectors.mjs says what each list holds): the order of
 * a List's items and where a typed letter goes, which file a picture of a Markdown is, and whether an app opens a bundle,
 * worked out by src/rows.mjs, src/nearby.mjs and src/opens.mjs, and the cases.
 */
import { nearbyFile } from '../src/nearby.mjs'
import { missing } from '../src/opens.mjs'
import { inOrder, typedAt, typing } from '../src/rows.mjs'

const names = (...list) => list.map((name) => ({ name }))
const BY_NAME = [{ field: 'name' }]
const FOLDER = [
  { name: 'week-10.pdf', size: 90, at: 3, file: true },
  { name: 'Invoices', file: false },
  { name: 'week-2.pdf', size: 400, at: 1, file: true },
  { name: 'archive', file: false },
  { name: 'Notes.md', size: 90, file: true },
]

const ORDERS = [
  ['no order: as they came', names('b', 'a'), null],
  ['an empty one too', names('b', 'a'), []],
  ['capitals don’t count', names('banana', 'Apple', 'cherry'), BY_NAME],
  ['only capitals tell them apart', names('kyoto', 'Kyoto', 'KYOTO'), BY_NAME],
  ['2 before 10', names('week 10', 'week 2', 'week 1'), BY_NAME],
  ['fewer zeros first', names('007', '7', '07', '8'), BY_NAME],
  ['digits longer than a number holds', names('a99999999999999999999', 'a100000000000000000000'), BY_NAME],
  ['the shorter first', names('report.pdf', 'report'), BY_NAME],
  ['digits and letters', names('a', '1', 'b1', 'b'), BY_NAME],
  ['accents count, as units', names('ébano', 'zebra', 'Éter', 'eco'), BY_NAME],
  ['other writings', names('東京', 'Ωmega', 'ωhm', 'яблоко', 'Ёлка'), BY_NAME],
  ['one whose lower case is two', names('İzmir', 'izmir', 'j'), BY_NAME],
  ['outside the first plane', names('😀', 'z', '\uffee'), BY_NAME],
  ['turned around', names('a', 'B', 'c'), [{ field: 'name', dir: 'desc' }]],
  ['a direction nobody knows is asc', names('b', 'a'), [{ field: 'name', dir: 'down' }]],
  ['folders first, then the largest', FOLDER, [{ field: 'file' }, { field: 'size', dir: 'desc' }, { field: 'name' }]],
  ['without the field: last', FOLDER, [{ field: 'at' }]],
  ['turned around, last too', FOLDER, [{ field: 'at', dir: 'desc' }]],
  ['still equal: as they came', FOLDER, [{ field: 'file' }]],
  ['numbers before texts', [{ v: 'a' }, { v: 10 }, { v: 9 }, { v: '1' }, { v: null }, { v: true }], [{ field: 'v' }]],
  ['what is neither is not there', [{ v: [1] }, { v: 'b' }, { v: { a: 1 } }, { v: 'a' }], [{ field: 'v' }]],
  [
    'a fourth entry isn’t read',
    [
      { a: 1, b: 1, c: 1, d: 2 },
      { a: 1, b: 1, c: 1, d: 1 },
    ],
    ['a', 'b', 'c', 'd'].map((field) => ({ field })),
  ],
]

/** Each: the names drawn, which has the focus, and the letters with the time of each. */
const LETTERS = [
  ['one letter', ['archive', 'notes', 'week'], -1, [['w', 0]]],
  [
    'a word',
    ['harbour', 'hills', 'hill-2'],
    0,
    [
      ['h', 0],
      ['i', 300],
      ['l', 600],
    ],
  ],
  [
    'too late: another word',
    ['harbour', 'ink', 'hill'],
    0,
    [
      ['h', 0],
      ['i', 1000],
    ],
  ],
  [
    'just in time',
    ['harbour', 'ink', 'hill'],
    0,
    [
      ['h', 0],
      ['i', 999],
    ],
  ],
  [
    'the same letter again: the next one',
    ['aa', 'ab', 'b', 'ac'],
    0,
    [
      ['a', 0],
      ['a', 200],
    ],
  ],
  [
    'and round',
    ['aa', 'ab', 'b', 'ac'],
    3,
    [
      ['a', 0],
      ['a', 200],
    ],
  ],
  [
    'from one that doesn’t begin so',
    ['aa', 'ab', 'b', 'ac'],
    2,
    [
      ['a', 0],
      ['a', 200],
    ],
  ],
  [
    'accents and capitals don’t count',
    ['Zoo', 'Água', 'era'],
    -1,
    [
      ['a', 0],
      ['G', 100],
    ],
  ],
  ['typed with an accent', ['zoo', 'agua'], -1, [['Á', 0]]],
  [
    'a space among letters',
    ['week', 'week 2'],
    -1,
    [
      ['w', 0],
      ['e', 10],
      ['e', 20],
      ['k', 30],
      [' ', 40],
    ],
  ],
  ['a space first is none', ['week', ' odd'], 0, [[' ', 0]]],
  ['none begins so', ['week', 'notes'], 1, [['x', 0]]],
  ['nothing there', [], -1, [['a', 0]]],
]

const NOTES = { fn: 'demo::read', payload: { bucket: 'acme' }, field: 'key', folder: 'blog/post/' }
const WITH_ADDRESS = { ...NOTES, address: 'iii://demo/acme/' }
const PICTURES = [
  ['beside it', NOTES, 'img/quay.png'],
  ['with what follows its name', NOTES, ' ./img/quay.png?x=1#top '],
  ['one folder up', NOTES, '../shared/quay.jpg'],
  ['from the top', NOTES, '/quay.webp'],
  ['over the top', NOTES, '../../../quay.png'],
  ['from the top, over it', NOTES, '/../quay.png'],
  ['as far as the top', NOTES, '../../quay.png'],
  ['escapes', NOTES, 'caf%C3%A9%20one.png'],
  ['an escape beside what needs none', NOTES, '%20😀 caf%C3%A9.png'],
  ['an escaped slash is one', NOTES, 'a%2F..%2F..%2Fquay.png'],
  ['no escape at all', NOTES, '100%.png'],
  ['escapes that are no text', NOTES, '%ff.png'],
  ['an empty part', NOTES, 'img//quay.png'],
  ['a folder', NOTES, 'img/quay.png/'],
  ['nothing', NOTES, '  '],
  ['only what follows a name', NOTES, '#top'],
  ['an address', NOTES, 'https://example.com/quay.png'],
  ['an address, in capitals', NOTES, 'HTTPS://example.com/quay.png'],
  ['another computer', NOTES, '//example.com/quay.png'],
  ['a picture in the text', NOTES, 'data:image/png;base64,AAAA.png'],
  ['the worker’s own address, unsaid', NOTES, 'iii://demo/acme/x/quay.png'],
  ['the worker’s own address', WITH_ADDRESS, 'iii://demo/acme/x/quay%201.png'],
  ['of another place', WITH_ADDRESS, 'iii://demo/other/x/quay.png'],
  ['a drawing', NOTES, 'mark.svg'],
  ['no picture', NOTES, 'quay.pdf'],
  ['one that may hold keys', NOTES, 'id_rsa.png'],
  ['a file at the top', { ...NOTES, folder: '' }, 'quay.png'],
  ['a folder said without its last slash', { ...NOTES, folder: 'blog/post' }, 'quay.png'],
  ['the field is in the payload already', { ...NOTES, payload: { bucket: 'acme', key: 'x' } }, 'quay.png'],
  ['no payload', { fn: 'demo::read', field: 'path', folder: 'a/' }, 'quay.png'],
]

const BUNDLES = [
  ['its own number', { catalog: 14 }, { catalog: 14 }],
  ['an older one', { catalog: 12 }, { catalog: 10 }],
  ['no number is 1', { catalog: 1 }, {}],
  ['a newer one', { catalog: 12 }, { catalog: 14 }],
  ['an app from before without', { catalog: 12 }, { catalog: 14, without: [13] }],
  ['13 is missing and isn’t used', { catalog: 12, draws: [14] }, { catalog: 14, without: [13] }],
  ['13 is missing, and may be used', { catalog: 12, draws: [14] }, { catalog: 14 }],
  ['12 and 13 are missing', { catalog: 11, draws: [14] }, { catalog: 14, without: [13] }],
  ['both are out of order', { catalog: 11, draws: [13, 14] }, { catalog: 14, without: [12] }],
  ['what it does without is drawn', { catalog: 14 }, { catalog: 14, without: [13] }],
  ['the number itself can’t be left out', { catalog: 13 }, { catalog: 14, without: [13] }],
]

export const rowsVectors = ({ unique }) => ({
  orders: unique(ORDERS).map(([name, items, order]) => ({
    name,
    items,
    order,
    drawn: inOrder(items, order).map((item) => items.indexOf(item)),
  })),
  letters: unique(LETTERS).map(([name, drawn, focus, typed]) => {
    const items = names(...drawn)
    let [words, at, now] = ['', 0, focus]
    const goes = typed.map(([letter, ms]) => {
      words = typing(words, at, letter, ms)
      at = ms
      const to = typedAt(items, 'name', words, now)
      if (to >= 0) now = to
      return to
    })
    return { name, drawn, focus, typed: typed.map(([letter, ms]) => ({ letter, ms })), goes }
  }),
})

export const nearbyVectors = ({ unique }) =>
  unique(PICTURES).map(([name, nearby, says]) => ({ name, nearby, says, file: nearbyFile(nearby, says) }))

export const opensVectors = ({ unique }) =>
  unique(BUNDLES).map(([name, app, bundle]) => ({ name, app, bundle, missing: missing(app, bundle) }))

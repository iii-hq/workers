/** The cases of vectors/parts.json (gen-vectors.mjs says what each list holds): the boards' projects, and the hostile ones. */
import * as parts from '../src/parts.mjs'

const p = (done, review = 0, doing = 0, todo = 0) => [
  { state: 'done', value: done },
  { state: 'review', value: review },
  { state: 'doing', value: doing },
  { state: 'todo', value: todo },
]

const STRETCHES = [
  ['a milestone', 80, p(7, 1, 3, 1)],
  ['the states in another order, one twice', 80, [...p(3, 1, 3, 1).reverse(), { state: 'done', value: 4 }]],
  ['out of a larger total', 80, p(7, 1, 3), 24],
  ['a total smaller than the sum counts for nothing', 80, p(7, 1, 3, 1), 5],
  ['all of it done', 80, p(14)],
  ['nothing done', 80, p(0, 0, 0, 9)],
  ['nothing at all', 80, []],
  ['one of four hundred is still seen', 80, p(398, 0, 1, 1)],
  ['two too small to see, off the longest', 60, p(1, 1, 1, 200)],
  ['the longest gives only down to its least, then the next', 14.5, p(20, 19, 1, 0)],
  ['room for no part: the largest', 9, p(3, 2, 2, 1)],
  ['room for no part, and equals: the first', 9, p(2, 2, 2, 0)],
  ['room for no part: to do is the largest', 9, p(1, 1, 1, 8)],
  [
    'names and values that are none',
    80,
    [
      { state: 'past', value: 3 },
      { state: 'lost', value: 2 },
      { state: 'doing', value: -4 },
      { state: 'review', value: null },
      { value: 1 },
    ],
  ],
]

const WEBHOOKS = [
  { id: 'rp', label: 'Retry policy, done', n: 1, parts: p(14) },
  { id: 'sp', label: 'Signed payloads, 2 days late', n: 2, parts: p(7, 1, 3, 1) },
  { id: 'sa', label: 'Security audit, 2 days early', n: 3, parts: p(4, 1, 2, 3) },
  { id: 'ga', label: 'Dashboard GA, 4 days late', n: 4, parts: p(0, 1, 0, 8) },
]
const WHOLE = { parts: p(24, 3, 4, 13) }
const SHAPES = [
  ['one arc', { ...WHOLE, arcs: [WEBHOOKS[1]] }],
  ['4 arcs', { ...WHOLE, arcs: WEBHOOKS }],
  [
    '24 arcs',
    {
      ...WHOLE,
      arcs: Array.from({ length: 24 }, (_, i) => ({
        id: `s${i}`,
        label: `Step ${i + 1}`,
        n: i + 1,
        parts: p(i < 9, 0, i === 9, i > 9),
      })),
    },
  ],
  ['none yet', { ...WHOLE, arcs: [] }],
  ['one of value 0', { ...WHOLE, arcs: [...WEBHOOKS.slice(0, 2), { id: 'new', label: 'Later', n: 3, parts: [] }] }],
]
const RINGS = [
  ...[72, 96, 184, 290].flatMap((z) => SHAPES.map(([name, props]) => [`${name}, ${z} dp`, z, props])),
  ['numbers on 4 arcs, 184 dp', 184, { ...WHOLE, arcs: WEBHOOKS, numbers: true }, true],
  ['numbers on 4 arcs, 290 dp', 290, { ...WHOLE, arcs: WEBHOOKS, numbers: true }],
  ['numbers under 160 dp: none', 159, { ...WHOLE, arcs: WEBHOOKS, numbers: true }],
  [
    'numbers with no n: none, and no room for them',
    184,
    { ...WHOLE, arcs: [{ id: 'a', label: 'A', parts: p(1, 0, 0, 1) }], numbers: true },
  ],
  ['24 numbers: those that don’t touch, the selected first', 184, { ...SHAPES[2][1], numbers: true, selected: 's4' }],
  ['no outside', 96, { ...WHOLE }],
  [
    'a step that waits for the person',
    112,
    {
      parts: p(4, 0, 1, 1),
      arcs: [0, 1, 2].map((i) => ({
        id: `${i}`,
        label: 'A step',
        value: 1,
        ...(i === 1 && { tone: 'attention' }),
        parts: p(1),
      })),
    },
  ],
  [
    'a length of its own',
    96,
    {
      ...WHOLE,
      arcs: [
        { ...WEBHOOKS[0], value: 3 },
        { ...WEBHOOKS[1], value: 1 },
      ],
    },
  ],
  ['all of value 0: evenly', 96, { parts: [], arcs: ['a', 'b', 'c'].map((id) => ({ id, label: id, parts: [] })) }],
  ['all done', 96, { parts: p(24), arcs: [{ ...WEBHOOKS[0] }] }],
  ['one thing done of 400', 96, { parts: p(1, 0, 0, 399), arcs: [] }],
  [
    'in review from the start, and to the end',
    96,
    {
      parts: p(0, 2, 2),
      arcs: [
        { id: 'a', label: 'A', parts: p(0, 2, 2) },
        { id: 'b', label: 'B', parts: p(1) },
      ],
    },
  ],
  [
    'the same id twice: the first counts',
    96,
    { parts: [], arcs: [WEBHOOKS[0], { ...WEBHOOKS[1], id: 'rp' }, WEBHOOKS[2]] },
  ],
  ['smaller than a Ring is', 10, { ...WHOLE }],
  ['larger than a Ring is', 900, { ...WHOLE, arcs: WEBHOOKS }],
]

/** Text at a size of 1 dp: a digit takes 0.6, a sign 0.8. */
const MIDDLES = [
  ['55%, 96 dp', 96, false, { text: 1.2, unit: 0.8 }],
  ['55% and 24 of 44, 96 dp: the line isn’t drawn', 96, false, { text: 1.2, unit: 0.8, detail: [50, 16] }],
  ['55% and 24 of 44 done, 184 dp', 184, false, { text: 1.2, unit: 0.8, detail: [80, 16] }],
  ['55% and 24 of 44 done, 285 dp with chips', 285, true, { text: 1.2, unit: 0.8, detail: [92, 20] }],
  ['1,204/2,310 shrinks', 96, false, { text: 2.7, unit: 3.3 }],
  ['no text: no line either', 184, false, { text: 0, detail: [80, 16] }],
  ['a ring too small for words', 40, false, { text: 1.8, unit: 0.8 }],
]

const UTC = 'Etc/UTC'
const day = (month, date, hour = 12) => Date.UTC(month === 1 ? 2027 : 2026, month - 1, date, hour)
const NOW = day(12, 15, 14)
const ROADS = [
  ['late', 516, UTC, { from: day(12, 1), due: day(12, 20), lands: day(12, 22), now: NOW }],
  ['early', 516, UTC, { from: day(12, 7), due: day(12, 30), lands: day(12, 28), now: NOW }],
  [
    'on the day, hours after: the diamond alone',
    516,
    UTC,
    { from: day(12, 1), due: day(12, 20, 1), lands: day(12, 20, 23), now: NOW },
  ],
  [
    'the same two in São Paulo are two days',
    516,
    'America/Sao_Paulo',
    { from: day(12, 1), due: day(12, 20, 1), lands: day(12, 20, 23), now: NOW },
  ],
  ['past due, still going', 317, UTC, { from: day(12, 1), due: day(12, 12), lands: day(12, 18), now: NOW }],
  ['past both', 317, UTC, { from: day(12, 1), due: day(12, 12), lands: day(12, 13), now: NOW }],
  ['not begun', 317, UTC, { from: day(12, 18), due: day(12, 30), lands: day(12, 30), now: NOW }],
  ['no due day', 317, UTC, { from: day(12, 1), lands: day(12, 28), now: NOW }],
  ['no day it lands', 317, UTC, { from: day(12, 1), due: day(12, 20), now: NOW }],
  ['nothing but a start', 317, UTC, { from: day(12, 1), now: NOW }],
  ['no start', 317, UTC, { due: day(12, 20), lands: day(12, 22), now: NOW }],
  ['nothing at all', 317, UTC, { now: NOW }],
  ['120 dp', 120, UTC, { from: day(12, 1), due: day(12, 20), lands: day(12, 21), now: NOW }],
  ['no room at all', 8, UTC, { from: day(12, 1), due: day(12, 20), lands: day(12, 22), now: NOW }],
]

const span = (id, from, to, more = {}) => ({ id, from, to, due: to, ...more })
const LANES = [
  [
    'Webhooks v2',
    UTC,
    [
      span('rp', day(11, 9), day(12, 1), { lands: day(12, 1) }),
      span('sp', day(12, 1), day(12, 20), { lands: day(12, 22) }),
      span('sa', day(12, 7), day(12, 30), { lands: day(12, 28) }),
      span('ga', day(12, 14), day(1, 5), { lands: day(1, 9) }),
    ],
  ],
  [
    'Billing migration, given out of order',
    UTC,
    [
      span('cu', day(1, 11), day(1, 22), { lands: day(1, 30) }),
      span('so', day(12, 20), day(1, 11), { lands: day(1, 19) }),
      span('rb', day(12, 2), day(12, 19), { lands: day(12, 27) }),
      span('wb', day(11, 11), day(12, 3), { lands: day(12, 3) }),
    ],
  ],
  ['no spans', UTC, []],
  [
    'one after another: they touch and share a line',
    UTC,
    [span('a', day(12, 1), day(12, 8)), span('b', day(12, 8), day(12, 15)), span('c', day(12, 15), day(12, 22))],
  ],
  [
    'lands later the same day: not late, and out of nobody’s way',
    UTC,
    [span('a', day(12, 1), day(12, 8, 6), { lands: day(12, 8, 20) }), span('b', day(12, 8, 6), day(12, 15))],
  ],
  [
    'a line of its own, whatever is there',
    UTC,
    [
      span('a', day(12, 1), day(12, 20)),
      span('b', day(12, 5), day(12, 9), { line: 0 }),
      span('c', day(12, 6), day(12, 8), { line: 3 }),
    ],
  ],
  [
    'work with no end holds its line',
    UTC,
    [{ id: 'a', from: day(12, 1), open: true }, span('b', day(1, 5), day(1, 9)), { id: 'c', open: true }],
  ],
  [
    'skipped: no start, no end, one that ends before it starts, and an id twice',
    UTC,
    [
      { id: 'a', due: day(12, 8) },
      { id: 'b', from: day(12, 1) },
      span('c', day(12, 8), day(12, 1)),
      span('d', day(12, 1), day(12, 8)),
      span('d', day(12, 2), day(12, 9)),
      span('e', day(12, 2), day(12, 9)),
    ],
  ],
  [
    'its end from due, then from lands',
    UTC,
    [
      { id: 'a', from: day(12, 1), due: day(12, 8) },
      { id: 'b', from: day(12, 2), lands: day(12, 9) },
      { id: 'c', from: day(12, 8), to: day(12, 10) },
    ],
  ],
  [
    'fourteen at once: the last ones share the twelfth',
    UTC,
    Array.from({ length: 14 }, (_, i) => span(`s${i}`, day(12, 1), day(12, 20))),
  ],
]

/** A capsule from 100 on, whose words would begin at 112. */
const WORDS = [
  ['now is far', [100, 400], { now: 350 }, { label: 100, detail: 60 }],
  ['they begin 1 dp after now: they stay', [100, 300], { now: 111 }, { label: 100, detail: 60 }],
  ['they begin 8 dp after now: they stay', [100, 300], { now: 104 }, { label: 100 }],
  ['they begin 1 dp after now and are too long: they stay, cut', [100, 300], { now: 111 }, { label: 250, detail: 60 }],
  ['they begin under now: after it', [100, 300], { now: 112 }, { label: 100 }],
  [
    'now runs through them: after it, with no room for the detail',
    [100, 300],
    { now: 150 },
    { label: 100, detail: 60 },
  ],
  ['now runs through them, with no room after it: they end before it', [100, 260], { now: 170 }, { label: 100 }],
  ['now runs through them, with no room on either side', [100, 260], { now: 130 }, { label: 130 }],
  ['they end 1 dp before now: they stay', [100, 300], { now: 153 }, { label: 40 }],
  ['now runs through the detail alone: both after it', [100, 300], { now: 170 }, { label: 40, detail: 30 }],
  ['they begin 3 dp after a face: they stay', [100, 300], { faces: [85, 109] }, { label: 100 }],
  ['they begin under a face: after it', [100, 300], { faces: [101, 125] }, { label: 100 }],
  ['a face with no room after it: they end before it', [100, 260], { faces: [190, 214] }, { label: 100 }],
  ['after now, under the face beside it: after both', [100, 300], { now: 104, faces: [109, 133] }, { label: 100 }],
  [
    'now and the face beside it run through them',
    [100, 400],
    { now: 150, faces: [155, 179] },
    { label: 100, detail: 60 },
  ],
  ['a short label, whole', [0, 50], {}, { label: 20, detail: 60 }],
  ['no room', [0, 40], {}, { label: 60 }],
]

/** `line`: all on one, so that only their words are in question. */
const on = (line, id, from, to) => span(id, day(12, from), day(12, to), { line })
const WRITTEN = [
  [
    'fourteen at once: of those on the last line the first has words',
    Array.from({ length: 14 }, (_, i) => span(`s${i}`, day(12, 1 + i), day(12, 16 + i))),
    Array.from({ length: 14 }, (_, i) => [12 + i * 13, 54 + i * 13]),
  ],
  [
    'one that lost its words is in nobody’s way',
    [on(0, 'a', 1, 12), on(0, 'b', 4, 15), on(0, 'c', 8, 20)],
    [
      [12, 60],
      [50, 98],
      [90, 130],
    ],
  ],
  [
    'by the day they begin, not by their place in the array, and that of equals',
    [on(0, 'late', 9, 20), on(0, 'first', 2, 12), on(1, 'one', 2, 12), on(1, 'other', 2, 15)],
    [
      [100, 150],
      [60, 104],
      [12, 60],
      [12, 72],
    ],
  ],
  [
    '6 dp apart they are both read, under it they aren’t',
    [on(0, 'a', 1, 5), on(0, 'b', 4, 9), on(1, 'c', 1, 5), on(1, 'd', 4, 9)],
    [
      [12, 60],
      [66, 99],
      [12, 60],
      [65.5, 99],
    ],
  ],
  [
    'words put after the line of now count where they are',
    [on(0, 'a', 1, 20), on(0, 'b', 3, 9)],
    [
      [180, 240],
      [40, 88],
    ],
  ],
  [
    'an open one with no start is before all, and one with no words is in nobody’s way',
    [on(0, 'a', 1, 20), { id: 'o', open: true, line: 0 }, on(1, 'b', 1, 9), on(1, 'c', 2, 9)],
    [[12, 60], [50, 120], null, [20, 70]],
  ],
  ['a span that is skipped', [span('no', day(12, 9), day(12, 2)), on(0, 'a', 1, 9)], [null, [12, 60]]],
]

const TALL = [
  ['one line, wide', 1, 'wide', {}],
  ['two words tall, wide', 1, 'wide', { words: 36 }],
  ['a project of three lines', 3, 'wide', { words: 54 }],
  ['in a taller lane', 2, 'wide', { words: 54, given: 180 }],
  ['large text', 2, 'wide', { words: 104, small: 32 }],
  ['narrow', 2, 'narrow', {}],
  ['narrow, large text', 2, 'narrow', { small: 32 }],
  ['dense', 2, 'dense', { small: 32 }],
]

const AXIS = { from: day(11, 6, 0), to: day(1, 31, 0), w: 1068 }
const block = (state, n, more = {}) => Array.from({ length: n }, () => ({ state, ...more }))
const PLACES = [
  ['a milestone, late', AXIS, span('sp', day(12, 1), day(12, 20), { lands: day(12, 22), parts: p(7, 1, 3, 1) })],
  [
    'late by so little that no way is drawn',
    { ...AXIS, w: 300 },
    span('sp', day(12, 1), day(12, 20), { lands: day(12, 21), parts: p(7, 1, 3, 1) }),
  ],
  ['early', AXIS, span('sa', day(12, 7), day(12, 30), { lands: day(12, 28), parts: p(4, 1, 2, 3) })],
  ['no due day: late from its end', AXIS, { id: 'a', from: day(12, 1), to: day(12, 20), lands: day(12, 27) }],
  ['due before its end', AXIS, span('a', day(12, 1), day(12, 24), { due: day(12, 20), lands: day(12, 27) })],
  ['a day: as wide as the least', { ...AXIS, w: 400 }, span('a', day(12, 1), day(12, 2), { parts: p(1, 1) })],
  ['cut at the start', AXIS, span('a', day(10, 20), day(11, 20), { parts: p(2, 0, 1, 1) })],
  [
    'cut at the end, and lands out of view',
    AXIS,
    span('a', day(1, 20), day(2, 9), {
      due: Date.UTC(2027, 1, 9),
      to: Date.UTC(2027, 1, 9),
      lands: Date.UTC(2027, 1, 12),
      parts: p(0, 0, 0, 7),
    }),
  ],
  ['over before the axis begins', AXIS, span('a', day(10, 1), day(10, 20))],
  [
    'its tickets as blocks',
    AXIS,
    span('sp', day(12, 1), day(12, 20), {
      lands: day(12, 22),
      items: [
        ...block('done', 7),
        ...block('review', 1, { ask: true, id: 'KAN-58' }),
        ...block('doing', 3),
        ...block('todo', 1),
      ],
    }),
  ],
  ['blocks, dense', { ...AXIS, dense: true, h: 18 }, span('sp', day(12, 1), day(12, 20), { items: block('done', 3) })],
  [
    'too many blocks: a capsule of their counts',
    { ...AXIS, w: 390 },
    span('sp', day(12, 1), day(12, 20), {
      lands: day(12, 22),
      items: [...block('done', 7), ...block('review', 1), ...block('doing', 3), {}],
    }),
  ],
  ['work with no end', AXIS, { id: 'a', from: day(11, 20), open: true, parts: p(9, 1, 1, 4) }],
  ['work with no end, that begins later', AXIS, { id: 'a', from: day(1, 4), open: true }],
]

const PULSE = {
  ids: ['you', 'lands', 'webhooks', 'billing', 'mobile', 'search', 'docs', 'now', 'done'],
  layouts: [
    {
      rows: [
        { cells: [{ tiles: ['you'] }] },
        { each: ['webhooks', 'billing', 'mobile', 'search', 'docs'], min: 150 },
        { cells: [{ tiles: ['lands', 'now', 'done'] }] },
      ],
    },
    {
      from: 900,
      rows: [
        {
          cells: [
            { w: 0.575, tiles: ['you'] },
            { w: 0.425, tiles: ['lands'] },
          ],
          height: 236,
        },
        { each: ['webhooks', 'billing', 'mobile', 'search', 'docs'], min: 200, grow: true },
        {
          cells: [
            { w: 0.575, tiles: ['now'] },
            { w: 0.425, tiles: ['done'] },
          ],
          height: 206,
        },
      ],
    },
  ],
}
const PULSE_HEIGHTS = {
  you: 212,
  lands: 230,
  webhooks: 210,
  billing: 210,
  mobile: 210,
  search: 188,
  docs: 188,
  now: 206,
  done: 190,
}
const PROJECT = {
  ids: ['progress', 'm1', 'm2', 'm3', 'm4', 'land', 'you', 'now', 'just'],
  layouts: [
    { from: 0, rows: [{ each: ['progress', 'm1', 'm2', 'm3', 'm4', 'land', 'you', 'now', 'just'], min: 4000 }] },
    {
      from: 1100,
      rows: [
        {
          grow: true,
          cells: [
            { width: 392, tiles: ['progress'] },
            { tiles: ['m1', 'm2', 'm3', 'm4', 'land'] },
            { width: 352, tiles: ['you', 'now', 'just'], grow: 'now' },
          ],
        },
      ],
    },
  ],
}
const PROJECT_HEIGHTS = {
  progress: 700,
  m1: 76,
  m2: 152,
  m3: 152,
  m4: 152,
  land: 200,
  you: 292,
  now: 280,
  just: 190,
}
const ABC = { ids: ['a', 'b', 'c'] }
const FLAT = { a: 100, b: 60, c: 80 }
const BOARDS = [
  ['the Pulse on a computer, its height given', 1320, PULSE, PULSE_HEIGHTS, { height: 816 }],
  ['the Pulse on a computer, as tall as it asks', 1320, PULSE, PULSE_HEIGHTS],
  ['the Pulse on a tablet: the narrow layout', 899, PULSE, PULSE_HEIGHTS],
  ['the Pulse on a phone', 361, { ...PULSE, gap: 10 }, PULSE_HEIGHTS],
  ['a project on a computer', 1320, PROJECT, PROJECT_HEIGHTS, { height: 816 }],
  ['a project on a phone', 361, PROJECT, PROJECT_HEIGHTS],
  ['taller than its box: it scrolls', 1320, PROJECT, PROJECT_HEIGHTS, { height: 400 }],
  ['no layouts: one under another', 400, ABC, FLAT],
  [
    'narrower than the first layout: the first all the same',
    200,
    { ...ABC, layouts: [{ from: 300, rows: [{ each: ['c', 'a', 'b'], min: 90 }] }] },
    FLAT,
  ],
  ['a last line that isn’t full', 300, { ...ABC, layouts: [{ rows: [{ each: ['a', 'b', 'c'], min: 120 }] }] }, FLAT],
  ['narrower than min: one in a line', 100, { ...ABC, layouts: [{ rows: [{ each: ['a', 'b'], min: 120 }] }] }, FLAT],
  ['min 160 when it isn’t said', 340, { ...ABC, layouts: [{ rows: [{ each: ['a', 'b', 'c'] }] }] }, FLAT],
  [
    'ids nobody has, one twice, one hidden, and a cell left with none',
    400,
    {
      ...ABC,
      layouts: [
        {
          rows: [
            { cells: [{ tiles: ['x'] }, { tiles: ['a', 'a'] }, { tiles: ['b'] }] },
            { cells: [{ tiles: ['a'] }] },
            { each: ['c'] },
          ],
        },
      ],
    },
    FLAT,
    { hidden: ['b'] },
  ],
  ['one that no layout names isn’t there', 400, { ...ABC, layouts: [{ rows: [{ each: ['b'] }] }] }, FLAT],
  [
    'a cell that is shorter: the one grow names',
    400,
    { ...ABC, layouts: [{ rows: [{ cells: [{ tiles: ['a'] }, { tiles: ['b'] }] }] }] },
    FLAT,
  ],
  [
    'grow names the first of two',
    412,
    {
      ids: ['a', 'b', 'c', 'd'],
      layouts: [{ rows: [{ cells: [{ tiles: ['a'] }, { tiles: ['b', 'd'], grow: 'b' }] }] }],
    },
    { a: 200, b: 60, c: 80, d: 20 },
  ],
  [
    'widths that ask for too much: all alike',
    300,
    {
      ...ABC,
      layouts: [{ rows: [{ cells: [{ width: 200, tiles: ['a'] }, { width: 200, tiles: ['b'] }, { tiles: ['c'] }] }] }],
    },
    FLAT,
  ],
  [
    'widths that leave the rest nothing: all alike',
    300,
    { ...ABC, layouts: [{ rows: [{ cells: [{ width: 288, tiles: ['a'] }, { tiles: ['b'] }] }] }] },
    FLAT,
  ],
  [
    'widths alone, with room left at the end',
    600,
    {
      ...ABC,
      layouts: [
        {
          rows: [
            {
              cells: [
                { width: 200, tiles: ['a'] },
                { width: 100, tiles: ['b'] },
              ],
            },
          ],
        },
      ],
    },
    FLAT,
  ],
  [
    'two rows that grow, one of lines',
    300,
    {
      ...ABC,
      layouts: [
        {
          rows: [
            { grow: true, cells: [{ tiles: ['a'] }] },
            { grow: true, each: ['b', 'c'], min: 200 },
          ],
        },
      ],
    },
    FLAT,
    { height: 400 },
  ],
  [
    'a height with nothing that grows: the rest stays free',
    300,
    { ...ABC, layouts: [{ rows: [{ each: ['a', 'b', 'c'], min: 80 }] }] },
    FLAT,
    { height: 400 },
  ],
  [
    'narrower than its gaps: nothing is under 0 wide',
    20,
    { ...ABC, layouts: [{ rows: [{ cells: [{ tiles: ['a'] }, { width: 40, tiles: ['b'] }, { tiles: ['c'] }] }] }] },
    FLAT,
  ],
  ['nothing', 300, { ids: [] }, {}],
]

/** vectors/parts.json. `tidy` rounds, `said` leaves out what isn't there, `unique` checks the names. */
export function partsVectors({ tidy, said, unique }) {
  const line = (list) => list.map((s) => ({ ...s, from: tidy(s.from), to: tidy(s.to) }))
  const numbers = (o) => Object.fromEntries(Object.entries(o).map(([k, v]) => [k, typeof v === 'number' ? tidy(v) : v]))
  return {
    stretches: unique(STRETCHES).map(([name, length, list, total]) => {
      const least = { done: 6, review: 3, doing: 3 }
      const share = parts.stretch(length, parts.countsOf(list, total), least)
      return { ...said({ name, length, parts: list, total }), least, ...numbers(share) }
    }),
    rings: unique(RINGS).map(([name, size, props, taps]) => {
      const { inside, arcs, chips, ...ring } = parts.placeRing(size, props)
      const at = (turn, out) => tidy([out * Math.sin(2 * Math.PI * turn), -out * Math.cos(2 * Math.PI * turn)])
      const places = taps && [
        ...arcs.map((a) => at(a.from + 0.001, ring.R)),
        ...arcs.map((a) => at(a.to + 0.001, ring.h + 1)),
        at(0.4, ring.h - 1),
        [ring.z / 2, ring.z / 2],
      ]
      return {
        ...said({ name, size, ...props }),
        place: {
          ...numbers(ring),
          inside: line(inside),
          outside:
            arcs?.map(({ id, from, to, dot, tone, parts: list }) => ({
              ...said({ id, from: tidy(from), to: tidy(to), dot, tone }),
              parts: line(list),
            })) ?? null,
          chips: chips.map((c) => ({ ...c, at: tidy(c.at) })),
        },
        ...(places && { taps: places.map((xy) => ({ at: xy, arc: parts.arcAt({ ...ring, arcs }, ...xy) })) }),
      }
    }),
    middles: unique(MIDDLES).map(([name, size, chips, words]) => {
      const ring = parts.placeRing(size, { arcs: WEBHOOKS, numbers: chips })
      const { size: text, detail } = parts.middleOf(ring, words)
      return { name, size, h: tidy(ring.h), words, text: tidy(text), detail }
    }),
    roads: unique(ROADS).map(([name, w, zone, days]) => {
      const { dash, ...road } = parts.placeRoad(w, days, zone)
      return { name, w, zone, ...days, place: { ...numbers(road), dash: dash && tidy(dash) } }
    }),
    lanes: unique(LANES).map(([name, zone, spans]) => ({ name, zone, spans, ...parts.linesOf(spans, zone) })),
    words: unique(WORDS).map(([name, ends, over, wide]) => {
      const place = parts.placeWords(ends, over, wide)
      return { name, ends, ...over, ...wide, place: place && numbers(place) }
    }),
    written: unique(WRITTEN).map(([name, spans, words]) => {
      const { at } = parts.linesOf(spans, UTC)
      return { name, spans, at, words, written: parts.writtenOf(spans, at, words) }
    }),
    tall: unique(TALL).map(([name, lines, form, given]) => {
      const lane = parts.laneOf(lines, form, given)
      return { name, lines, form, ...given, place: { ...numbers(lane), middles: tidy(lane.middles) } }
    }),
    spans: unique(PLACES).map(([name, axis, s]) => {
      const strip = { h: 26, now: NOW, zone: UTC, ...axis }
      const place = parts.placeSpan(s, strip)
      const { open, end } = place ?? {}
      return {
        ...{ name, ...strip, span: s },
        place: place && {
          ...said({ whole: place.whole && tidy(place.whole), radius: place.radius && tidy(place.radius) }),
          ...{ box: place.box && tidy(place.box), cut: place.cut, blocks: place.blocks && tidy(place.blocks) },
          parts: place.parts.map(numbers),
          ...{ due: place.due && tidy(place.due), lands: place.lands && tidy(place.lands) },
          ...{ way: place.way && tidy(place.way), open: open && tidy(open), end: tidy(end) },
        },
      }
    }),
    tiles: unique(BOARDS).map(([name, width, props, natural, { height, hidden } = {}]) => {
      const there = (id) => !hidden?.includes(id)
      const placed = parts.placeTiles(width, { ...props, height: height ?? null, there }, (id) => natural[id] ?? 0)
      return {
        ...said({ name, width, height, gap: props.gap, ids: props.ids, hidden, layouts: props.layouts }),
        natural,
        place: { layout: placed.layout, height: tidy(placed.height), tiles: placed.tiles.map(numbers) },
      }
    }),
  }
}

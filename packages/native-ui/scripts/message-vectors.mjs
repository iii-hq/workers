/** The cases of vectors/message.json (gen-vectors.mjs says what each list holds). */
import { crewOf, descriptorHas, foldMessages, messageHeight, pipSquares } from '../src/messages.mjs'

const FILE = { id: 'file', of: ['storage::putObject', 'storage::uploadFinish'], when: 'done', catalog: 10 }
const RUN = { id: 'run', of: ['ci::start'], when: 'started', catalog: 10 }
const put = (state = 'done') => ({ fn: 'storage::putObject', state })
const finish = (state = 'done') => ({ fn: 'storage::uploadFinish', state })
const other = { fn: 'storage::listObjects', state: 'done' }

/** [name, declarations, calls] */
const FOLDS = [
  ['no calls', [FILE], []],
  ['no declarations', [], [put(), other]],
  ['one call', [FILE], [put()]],
  ['two functions of one message, with other calls between', [FILE], [other, put(), other, finish(), put()]],
  ['one that runs waits for its end', [FILE], [put('started'), put()]],
  ['one that runs is there from the start when the message says so', [RUN], [{ fn: 'ci::start', state: 'started' }]],
  ['one that failed keeps its row', [FILE], [put('failed'), put(), put('failed')]],
  ['all of them failed', [FILE, RUN], [put('failed'), { fn: 'ci::start', state: 'failed' }]],
  [
    'two messages, each where its first call was',
    [FILE, RUN],
    [other, { fn: 'ci::start', state: 'done' }, put(), finish()],
  ],
  ['a function that two name is of the first', [FILE, { ...RUN, of: ['storage::putObject', 'ci::start'] }], [put()]],
  ['past the most calls of one, another begins', [FILE], Array.from({ length: 201 }, () => put())],
]

const at = (more) => ({
  height: 300,
  since: 10_000,
  wants: 420,
  most: 480,
  held: false,
  told: false,
  now: 11_000,
  ...more,
})

/** [name, asked] */
const HEIGHTS = [
  ['the first is taken at once', at({ height: null, since: 0, now: 0 })],
  ['no taller than it may be', at({ height: null, wants: 900 })],
  ['another a second later', at()],
  ['sooner than that it waits', at({ now: 10_400 })],
  ['less is a change too', at({ wants: 120, now: 10_999 })],
  ['none while it is held', at({ held: true, now: 60_000 })],
  ['at once when it was given other calls', at({ told: true, wants: 180, now: 10_100 })],
  ['given other calls, and held', at({ told: true, held: true, now: 10_100 })],
  ['what it has asks for nothing', at({ wants: 300, now: 10_001 })],
  ['what it has, at the most', at({ height: 480, wants: 700 })],
  ['nothing at all', at({ wants: 0 })],
]

/** [name, done, all] */
const PIPS = [
  ['nothing done', 0, 5],
  ['one each', 2, 5],
  ['as many as there may be', 7, 12],
  ['past them, in proportion', 13, 22],
  ['one of many is seen', 1, 400],
  ['none of many', 0, 400],
  ['all but one is not all', 399, 400],
  ['all', 22, 22],
  ['of nothing', 0, 0],
  ['more than all', 6, 5],
  ['less than none', -1, 5],
  ['a part of one', 1.5, 5],
]

/** [name, asked] */
const CREWS = [
  ['five checks with their names, as wide as a message is', { count: 5, width: 620, size: 28, words: true }],
  ['a day of twelve runs, each in the middle of its share', { count: 12, width: 608, size: 20, words: false }],
  ['on a phone they are smaller', { count: 24, width: 268, size: 20, words: false }],
  ['one alone', { count: 1, width: 300, size: 28, words: false }],
  ['none', { count: 0, width: 300, size: 28, words: false }],
  ['more than there may be, and never thinner than 4', { count: 60, width: 160, size: 28, words: false }],
  ['never wider than 40', { count: 2, width: 660, size: 90, words: true }],
]
/** As a host may keep them: what counts is less than a hundredth of a dp. */
const cut = (v) => Math.round(v * 1000) / 1000
const crew = ({ u, all, height }) => ({ u: cut(u), height: cut(height), all: all.map(({ x, h }) => [cut(x), cut(h)]) })

const HOST = { builtIn: ['chat', 'storage'], draws: 10 }

/** [name, descriptor]: `catalog` 11 is more than the host draws. */
const DESCRIPTORS = [
  ['an app and what it draws in the Chat', { v: 1, catalog: 10, app: true, messages: 1 }],
  ['no app: its messages', { v: 1, catalog: 10, app: false, messages: 1 }],
  ['a newer app is there, and says so', { v: 1, catalog: 11, app: true, messages: 1 }],
  [
    'a newer one in the place of a built-in: that one stays',
    { v: 2, replaces: 'storage', catalog: 11, app: true, messages: 1 },
  ],
  ['and with no messages there is nothing of it', { v: 2, replaces: 'storage', catalog: 11, app: true, messages: 0 }],
  ['one the host can draw is there', { v: 2, replaces: 'storage', catalog: 10, app: true, messages: 1 }],
  [
    'a newer one in the place of what the host has not',
    { v: 2, replaces: 'ledger', catalog: 11, app: true, messages: 1 },
  ],
  ['v 2 that replaces nothing', { v: 2, catalog: 11, app: true, messages: 1 }],
  ['v 1 replaces nothing, whatever it says', { v: 1, replaces: 'storage', catalog: 11, app: true, messages: 1 }],
  ['a replaces that is no key', { v: 2, replaces: 7, catalog: 10, app: true, messages: 1 }],
  ['a v nobody knows yet', { v: 3, replaces: 'storage', catalog: 10, app: true, messages: 1 }],
]

export const messageVectors = () => ({
  descriptors: DESCRIPTORS.map(([name, descriptor]) => ({
    name,
    ...HOST,
    descriptor,
    has: descriptorHas(descriptor, HOST),
  })),
  folds: FOLDS.map(([name, declarations, calls]) => ({
    name,
    declarations,
    calls,
    messages: foldMessages(declarations, calls),
  })),
  crews: CREWS.map(([name, asked]) => ({ name, ...asked, is: crew(crewOf(asked)) })),
  heights: HEIGHTS.map(([name, asked]) => ({ name, ...asked, is: messageHeight(asked) })),
  pips: PIPS.map(([name, done, all]) => ({ name, done, all, most: 12, is: pipSquares(done, all, 12) })),
})

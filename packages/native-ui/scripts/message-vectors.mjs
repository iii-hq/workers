/** The cases of vectors/message.json (gen-vectors.mjs says what each list holds). */
import { foldMessages, messageHeight, pipSquares } from '../src/messages.mjs'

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

const at = (more) => ({ height: 300, since: 10_000, wants: 420, most: 480, held: false, now: 11_000, ...more })

/** [name, asked] */
const HEIGHTS = [
  ['the first is taken at once', at({ height: null, since: 0, now: 0 })],
  ['no taller than it may be', at({ height: null, wants: 900 })],
  ['another a second later', at()],
  ['sooner than that it waits', at({ now: 10_400 })],
  ['less is a change too', at({ wants: 120, now: 10_999 })],
  ['none while it is held', at({ held: true, now: 60_000 })],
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

export const messageVectors = () => ({
  folds: FOLDS.map(([name, declarations, calls]) => ({
    name,
    declarations,
    calls,
    messages: foldMessages(declarations, calls),
  })),
  heights: HEIGHTS.map(([name, asked]) => ({ name, ...asked, is: messageHeight(asked) })),
  pips: PIPS.map(([name, done, all]) => ({ name, done, all, most: 12, is: pipSquares(done, all, 12) })),
})

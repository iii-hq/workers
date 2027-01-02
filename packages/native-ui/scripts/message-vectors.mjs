/** The cases of vectors/message.json (gen-vectors.mjs says what each list holds). */
import { crewOf, descriptorHas, foldMessages, MessageRule, messageHeight, pipSquares } from '../src/messages.mjs'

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

/** [name, text, is]: whether it is a line (context.answer), in characters of Unicode. A rule of the hosts alone, so each is written out. */
const LINES = [
  ['a few words', 'Checkout in one page, 17 of 23', true],
  ['what is around it does not count', '  17 of 23 are done\n', true],
  ['nothing', '', false],
  ['nothing but spaces', '  \n ', false],
  ['two lines', '17 of 23\nLands on Sunday', false],
  ['two lines, as Windows ends them', '17 of 23\r\nLands on Sunday', false],
  ['as long as it may be', 'a'.repeat(120), true],
  ['one more', 'a'.repeat(121), false],
  ['a character that is two units of UTF-16 is one', '\u{1F7E9}'.repeat(120), true],
  ['an e and its accent are two', 'e\u0301'.repeat(61), false],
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

const READS = [
  { id: 'file', reads: ['storage::readForMessage'] },
  { id: 'run', reads: ['storage::getRun'] },
  { id: 'bare' },
]
/** Those of the Context, one with the id of a message. */
const WIDGETS = [{ id: 'file', reads: ['storage::getUsage'] }, { id: 'bare' }]
const USAGE = 'storage::getUsage'
const [READ, STATE, REMOVE] = ['storage::readForMessage', 'storage::getRun', 'storage::deleteObject']
const mount = (at, message, id = 'file') => ({ at, message, id })
const inContext = (at, message, id = 'file') => ({ at, message, id, place: 'context' })
const press = (at, on) => ({ at, press: on })
const beside = (at, count) => ({ at, beside: count })
/** The file of a piece, and with no message, of one on a page or a widget. */
const read = (at, message, fn) => ({ at, may: 'read', message, fn })
const call = (at, fn) => ({ at, may: 'call', fn })
const copy = (at) => ({ at, may: 'copy' })
const stream = (at, message) => ({ at, may: 'stream', message })

/** [name, steps]: `press: 0`, `message: null`: on no message, but on a page or a widget of the worker's. */
const RULES = [
  [
    'by itself a message has only what its declaration reads',
    [mount(0, 1), read(10, 1, READ), read(10, 1, REMOVE), call(10, READ), call(10, REMOVE), copy(10)],
  ],
  [
    'a declaration with no reads has nothing',
    [mount(0, 1, 'bare'), read(10, 1, READ), read(10, 1, STATE), call(10, REMOVE)],
  ],
  [
    'a press lets it have the rest for five seconds',
    [
      mount(0, 1),
      press(1_000, 1),
      read(1_000, 1, REMOVE),
      call(1_000, REMOVE),
      copy(1_000),
      read(6_000, 1, REMOVE),
      call(6_000, REMOVE),
      copy(6_000),
      read(6_001, 1, REMOVE),
      call(6_001, REMOVE),
      copy(6_001),
      read(6_001, 1, READ),
    ],
  ],
  [
    'a piece reads what its own message declares, not what another one does',
    [mount(0, 1), mount(0, 2, 'run'), read(10, 1, STATE), read(10, 2, STATE), call(10, STATE), call(10, READ)],
  ],
  [
    'a press is on one message: the pieces of the other go on waiting, a request says of neither',
    [mount(0, 1), mount(0, 2), press(1_000, 1), read(1_500, 1, REMOVE), read(1_500, 2, REMOVE), call(1_500, REMOVE)],
  ],
  [
    'with a page or a widget there a request is taken for its own, and a piece is still judged by its message',
    [
      mount(0, 1),
      beside(0, 1),
      call(10, REMOVE),
      copy(10),
      read(10, 1, REMOVE),
      read(10, null, REMOVE),
      press(1_000, 0),
      read(1_000, 1, REMOVE),
    ],
  ],
  [
    'when the last page or widget closes nothing is let through that nobody pressed',
    [
      mount(0, 1),
      beside(0, 2),
      beside(8_000, 1),
      call(8_000, REMOVE),
      beside(9_000, 0),
      call(9_000, REMOVE),
      copy(9_000),
    ],
  ],
  [
    'one that was pressed just before it closed says what it has to for five seconds',
    [
      mount(0, 1),
      beside(0, 1),
      press(6_000, 0),
      beside(10_000, 0),
      call(15_000, REMOVE),
      call(15_001, REMOVE),
      read(10_500, 1, REMOVE),
    ].sort((a, b) => a.at - b.at),
  ],
  [
    'what a press began goes on when the message leaves the screen; its last picture has its files, and the next begins anew',
    [
      mount(0, 1),
      press(1_000, 1),
      { at: 2_000, gone: 1 },
      call(3_000, REMOVE),
      read(3_000, 1, REMOVE),
      read(3_000, 1, READ),
      press(3_500, 1),
      read(3_500, 1, REMOVE),
      call(6_500, REMOVE),
      mount(7_000, 2),
      read(7_000, 2, REMOVE),
    ],
  ],
  [
    'a hold that was taken back asked for nothing',
    [mount(0, 1), press(1_000, 1), { at: 1_500, takenBack: 1 }, call(1_500, REMOVE), read(1_500, 1, REMOVE)],
  ],
  [
    'a RemoteScreen is in no message, pressed or not',
    [mount(0, 1), stream(10, 1), press(1_000, 1), stream(1_000, 1), stream(1_000, null)],
  ],
  [
    'a widget of the Context has the files of its own reads, not of the message with its id, and the message not of its',
    [
      mount(0, 1),
      inContext(0, 2),
      read(10, 2, USAGE),
      read(10, 2, READ),
      read(10, 1, USAGE),
      read(10, 1, READ),
      call(10, USAGE),
      call(10, READ),
      call(10, REMOVE),
    ],
  ],
  [
    'alone it is held as a message is, and one with no reads has nothing',
    [
      inContext(0, 1),
      inContext(0, 2, 'bare'),
      call(10, REMOVE),
      copy(10),
      read(10, 2, USAGE),
      stream(10, 1),
      press(1_000, 1),
      read(1_000, 1, REMOVE),
      read(1_000, 2, REMOVE),
      stream(1_000, 1),
    ],
  ],
  [
    'a press on a message lets the script call for the widget too, and the other way round: a request says of neither',
    [
      mount(0, 1),
      inContext(0, 2),
      press(1_000, 1),
      call(1_500, REMOVE),
      read(1_500, 2, REMOVE),
      call(6_001, REMOVE),
      press(7_000, 2),
      call(7_500, REMOVE),
      read(7_500, 1, REMOVE),
    ],
  ],
  [
    'a worker of which no message was drawn has no such rule',
    [beside(0, 1), beside(5_000, 0), call(20_000, REMOVE), copy(20_000)],
  ],
]

/** The steps, each `may` with what comes of it. */
function followed(steps) {
  const rule = new MessageRule(READS, WIDGETS)
  return steps.map((step) => {
    const { at } = step
    if ('id' in step) rule.mount(step.message, step.id, step.place)
    else if ('gone' in step) rule.unmount(step.gone)
    else if ('beside' in step) rule.beside(step.beside, at)
    else if ('press' in step) rule.press(step.press, at)
    else if ('takenBack' in step) rule.takeBack(step.takenBack)
    else if (step.may === 'read') return { ...step, is: rule.mayRead(step.message, step.fn, at) }
    else if (step.may === 'call') return { ...step, is: rule.mayCall(step.fn, at) }
    else if (step.may === 'stream') return { ...step, is: rule.mayStream(step.message) }
    else return { ...step, is: rule.mayAct(at) }
    return step
  })
}

/** The engine of the conversation: the address the host has of it (null through SSH), the port it listens on, the namespace. */
const ACME = { host: 'mini.acme', port: 49908, namespace: 'default' }
const FAR = { ...ACME, host: null }
const STUDIO = { ...ACME, namespace: 'studio' }
const PUT = { fn: 'acme::put', input: { key: 'a' } }

/** [engine, command, call]: a command is that call, and nothing else. No reader of the SDK's says it, so each is written out. */
const SHELL = [
  // What it asks.
  [ACME, 'iii call acme::put key=a', PUT],
  [ACME, '/usr/local/bin/iii call acme::put key=a', PUT],
  [
    ACME,
    `iii call acme::put key=a.png size=3 ok=true n=007 'note=it is' at=2026-12-31 list='[1,2]'`,
    {
      fn: 'acme::put',
      input: { key: 'a.png', size: 3, ok: true, n: '007', note: 'it is', at: '2026-12-31', list: [1, 2] },
    },
  ],
  [ACME, `iii call acme::put --json '{"key":"b","size":1}' key=a`, { fn: 'acme::put', input: { key: 'a', size: 1 } }],
  [ACME, `iii call acme::put --json='{"key":"a"}'`, PUT],
  [ACME, `iii call acme::put key=a 'note=--port 1'`, { fn: 'acme::put', input: { key: 'a', note: '--port 1' } }],
  [ACME, 'iii call acme::put key=a --timeout-ms 9000', PUT],
  [ACME, `bash -lc 'iii call acme::put key=a'`, PUT],
  [ACME, `/bin/zsh -c "iii call acme::put key=a"`, PUT],
  [ACME, `sh -c 'iii call acme::put key=a'`, PUT],
  // This engine, and this namespace.
  [ACME, 'iii call acme::put key=a --port 49908', PUT],
  [ACME, 'iii call acme::put --port=49908 key=a', PUT],
  [ACME, 'iii call acme::put key=a --address localhost', PUT],
  [ACME, 'iii call acme::put key=a --address=127.0.0.1 --port=49908', PUT],
  [ACME, 'iii call acme::put key=a --engine ws://127.0.0.1:49908', PUT],
  [ACME, `iii call acme::put key=a --engine 'ws://[::1]:49908'`, PUT],
  [ACME, 'iii --engine=ws://localhost:49908/ call acme::put key=a', PUT],
  [ACME, 'iii call acme::put key=a --engine ws://Mini.Acme:49908', PUT],
  [ACME, 'iii call acme::put key=a --namespace default', PUT],
  [ACME, 'iii -ndefault call acme::put key=a', PUT],
  [FAR, 'iii call acme::put key=a --port 49908', PUT],
  [STUDIO, 'iii call acme::put key=a -n studio', PUT],
  // Nobody knows the engine.
  [null, 'iii call acme::put key=a', PUT],
  [null, 'iii call acme::put key=a --port 49908', null],
  // Another one, or one nobody can read.
  [ACME, 'iii call acme::put --port 49200 key=a', null],
  [ACME, 'iii call acme::put key=a --port=49200', null],
  [ACME, 'iii call acme::put key=a --port', null],
  [ACME, 'iii call acme::put key=a --port $PORT', null],
  [ACME, 'iii call acme::put key=a --address 10.0.0.7', null],
  [ACME, 'iii call acme::put key=a --engine ws://10.0.0.7:49908', null],
  [ACME, 'iii call acme::put key=a --engine ws://127.0.0.1', null],
  [ACME, 'iii call acme::put key=a --engine nowhere', null],
  [ACME, 'iii --engine=ws://10.0.0.7:49908 call acme::put key=a', null],
  [ACME, `bash -lc 'iii call acme::put key=a --port 49200'`, null],
  [FAR, 'iii call acme::put key=a --engine ws://mini.acme:49908', null],
  [ACME, 'iii call acme::put key=a --namespace studio', null],
  [ACME, 'iii call acme::put key=a -n studio', null],
  [ACME, 'iii -nstudio call acme::put key=a', null],
  [STUDIO, 'iii call acme::put key=a', null],
  [STUDIO, 'iii call acme::put key=a -n default', null],
  // It is said in another way.
  [ACME, `dash -c 'iii call acme::put key=a'`, null],
  [ACME, 'III_URL=ws://127.0.0.1:49908 iii call acme::put key=a', null],
  [ACME, 'III_URL=ws://10.0.0.7:49908 iii call acme::put key=a', null],
  [ACME, 'env III_URL=ws://127.0.0.1:49908 iii call acme::put key=a', null],
  [ACME, 'env -u III_URL iii call acme::put key=a', null],
  [ACME, 'export III_URL=ws://127.0.0.1:49908; iii call acme::put key=a', null],
  [ACME, 'unset III_URL; iii call acme::put key=a', null],
  // More than one plain command, or none.
  [ACME, 'cd /srv && iii call acme::put key=a', null],
  [ACME, 'iii call acme::put key=a | head -5', null],
  [ACME, 'iii call acme::put key=a > out.json', null],
  [ACME, 'iii call acme::put key=$(cat key.txt)', null],
  [ACME, `iii call acme::put 'key=a`, null],
  [ACME, 'echo iii call acme::put key=a', null],
  [ACME, 'iii call', null],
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
  shell: SHELL.map(([engine, command, call]) => ({ engine, command, call })),
  crews: CREWS.map(([name, asked]) => ({ name, ...asked, is: crew(crewOf(asked)) })),
  heights: HEIGHTS.map(([name, asked]) => ({ name, ...asked, is: messageHeight(asked) })),
  pips: PIPS.map(([name, done, all]) => ({ name, done, all, most: 12, is: pipSquares(done, all, 12) })),
  lines: LINES.map(([name, text, is]) => ({ name, text, is })),
  rules: RULES.map(([name, steps]) => ({ name, declarations: READS, widgets: WIDGETS, steps: followed(steps) })),
})

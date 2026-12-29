/** What a log says, from what the worker answers: every rule is a pure function. */
import { describe, expect, it } from 'vitest'
import {
  ALL,
  atLeast,
  bareText,
  chosen,
  clean,
  drawnText,
  type Hole,
  headline,
  holeText,
  newsLine,
  oneLine,
  partText,
  readSaidLines,
  readSaidLog,
  type SaidLog,
  type Sentence,
  saidText,
  sayParts,
  says,
  sayText,
  seconds,
  sections,
  sinceLive,
  thenAndNow,
  timeText,
  took,
  varied,
  voices,
  whyUnknown,
} from '../src/model/logs'
import { answerLines, answerSaid } from './logs'
import { at, HOUR, iso, type Json, NOW } from './world'

const ask = (hours: number, env = 'cour-prod'): Json => ({
  environment_id: env,
  from: iso(NOW - hours * HOUR),
  to: iso(NOW),
})
const log = (more: Json = {}): SaidLog => readSaidLog({ ...answerSaid(ask(3)), ...more }) as SaidLog
const of = (l: SaidLog, id: string): Sentence => l.sentences.find((s) => s.id === id) as Sentence
const hole = (h: Partial<Hole>): Hole => ({
  kind: 'text',
  values: [],
  distinct: 2,
  min: null,
  max: null,
  fresh: [],
  ...h,
})

describe('strangers’ text', () => {
  it('loses what would change how the screen reads, and nothing else', () => {
    expect(clean('\u001b[1;31mred\u001b[0m \u001b]0;title\u0007then')).toBe('red then')
    // Written to be read the other way round: the letters stay in the order they were written.
    expect(clean('picture\u202egnp.exe\u202c\u2066x\u2069\u200f')).toBe('picturegnp.exex')
    expect(clean('a\u0000b\u0008c\u200bd\ufeffe\u2028f')).toBe('abcdef')
    expect(clean('one\r\ntwo\rthree\tfour')).toBe('one\ntwo\nthree  four')
    for (const kept of ['خطأ في الاتصال', '日本語', '👩‍👩‍👧', 'naïve [x](https://a.example) **b** <i>', 'می‌خواهم'])
      expect(clean(kept)).toBe(kept)
  })
  it('is cut where it is long, never through a letter', () => {
    expect(clean('word'.repeat(10), 8)).toBe('wordword…')
    expect(clean(`${'a'.repeat(7)}😀b`, 8)).toBe('aaaaaaa…')
    expect(clean('x\ud800y')).toBe('xy')
    expect(oneLine('  at\n\n   one\tline ')).toBe('at one line')
  })
})

describe('an answer', () => {
  it('is read as the worker writes it', () => {
    const l = log()
    expect(l.read).toBe(13_927)
    expect(l.capped).toBeNull()
    expect(l.compared).toEqual({
      deployment: 'dep-cour-prod-57',
      number: 57,
      live: at(0, 13, 53, 56),
      unknown: null,
      partly: null,
    })
    expect(l.sentences).toHaveLength(18)
    expect(of(l, 'left')).toMatchObject({ who: 'iii', worker: null, level: 'warn', state: 'new', count: 6, before: 0 })
  })
  it('loses an entry that is none, never the others', () => {
    const groups = answerSaid(ask(3)).groups as Json[]
    const l = log({ groups: [null, 7, {}, { id: 'x' }, { ...groups[0], holes: [null, { values: 'no' }] }, ...groups] })
    // The same id twice is one row.
    expect(l.sentences).toHaveLength(18)
    expect(l.sentences[0].holes.map((h) => h.kind)).toEqual(['text', 'text'])
    expect(readSaidLog(null)).toBeNull()
    expect(readSaidLog({ read: 1 })).toBeNull()
    expect(readSaidLines({ lines: [null, { at: 'no' }, { at: iso(NOW) }] })?.lines).toHaveLength(1)
  })
  it('of nanoseconds and of a newer worker is read too', () => {
    const groups = answerSaid(ask(3)).groups as Json[]
    const l = log({
      groups: [{ ...groups[0], first: '2026-12-18T17:10:11.400000123Z', state: 'later', level: 'fatal' }],
      compared: { deployment_id: 'd' },
    })
    expect(l.sentences[0]).toMatchObject({ first: at(0, 14, 10, 11) + 400, state: 'unknown', level: 'info' })
    // One that nobody can place may be new.
    expect(newsLine(l)).toBe('Nothing new was found since this version')
  })
  it('of a sentence’s lines keeps their body and their request', () => {
    const page = readSaidLines(answerLines({ ...ask(3), group: 'oom' }))
    expect(page?.lines).toHaveLength(6)
    expect(page?.lines[0].body).toContain('History.keep')
    expect(readSaidLines(answerLines({ ...ask(3), group: 'route503' }))?.lines[0].trace).toMatch(/^[0-9a-f]{32}$/)
  })
})

describe('an answer that isn’t whole', () => {
  const groups = answerSaid(ask(3)).groups as Json[]
  const one = (id: string, more: Json = {}) => ({ ...groups.find((g) => g.id === id), ...more })
  const part = (more: Json = {}) =>
    log({
      read: 40_000,
      total: 412_000,
      whole: { problems: true, others: false },
      capped: { at: null, reason: 'lines', message: 'Every line marked as a warning or an error was read.' },
      groups: [
        one('pos503'),
        one('kept', { count: 312, state: 'unknown', buckets: [3, null, ...Array(22).fill(0)], before: undefined }),
      ],
      ...more,
    })
  it('counts what went wrong, and says of the rest that it is at least so much', () => {
    const l = part()
    const [bad, kept] = l.sentences
    expect([atLeast(l, bad), atLeast(l, kept)]).toEqual([false, true])
    expect(saidText(l, bad)).toMatch(/^\d+ times$/)
    expect(saidText(l, kept)).toBe('at least 312 times')
    expect(headline(l)).toBe('412,000 lines say at least 2 things')
    expect(partText(l)).toBe('Read in part, 40,000 of 412,000 lines')
    // How many there are isn't known: only what was read is said.
    expect(partText({ ...l, total: null })).toBe('Read in part, 40,000 lines')
    expect(partText(log())).toBeNull()
    expect(headline(l, [bad], false)).toMatch(/^\d+ lines say 1 thing$/)
    expect(headline(l, [kept], false)).toBe('At least 312 lines say 1 thing')
    expect(headline(part({ total: null }))).toBe('40,000 lines say at least 2 things')
    // Not read is not none.
    expect(kept.buckets.slice(0, 3)).toEqual([3, null, 0])
    expect(l.capped?.at).toBeNull()
  })
  it('takes an error that iii cloud keeps as info for one of the others, whatever its words say', () => {
    const l = part({
      groups: [
        one('kept', {
          say: '{0} ERROR charge refused',
          count: 1,
          state: 'unknown',
          buckets: [1, ...Array(23).fill(0)],
          before: undefined,
        }),
      ],
    })
    const [s] = l.sentences
    expect([s.level, atLeast(l, s), saidText(l, s)]).toEqual(['info', true, 'at least once'])
    expect(timeText(s, { ...l, from: NOW - 3 * HOUR, to: NOW }, NOW - 3 * HOUR + 60_000)).toBeNull()
    expect(newsLine(l)).toMatch(/^Nothing new was found since/)
  })
  it('never says which time it was of what wasn’t counted to the last', () => {
    const l = { ...part(), from: NOW - 3 * HOUR, to: NOW }
    const buckets = [1, ...Array(23).fill(0)]
    const at = NOW - 3 * HOUR + 1000
    expect(timeText({ ...l.sentences[1], buckets }, l, at)).toBeNull()
    expect(timeText({ ...l.sentences[0], buckets }, l, at)).toMatch(/^the first time/)
  })
  it('from a worker that doesn’t say what it read is whole, or isn’t', () => {
    expect(log().whole).toEqual({ problems: true, others: true })
    expect(log({ whole: undefined, capped: { at: iso(NOW), message: 'x' } }).whole).toEqual({
      problems: false,
      others: false,
    })
  })
})

describe('old words about something new', () => {
  const groups = answerSaid(ask(3)).groups as Json[]
  const old = groups.find((g) => g.id === 'health') as Json
  const hosts = (...values: string[]) => ({
    ...old,
    say: 'no answer from host={0}',
    level: 'error',
    state: 'same',
    holes: [{ kind: 'text', values: [], distinct: 3, new: values.map((value) => ({ value, count: 3 })) }],
  })
  it('stand by themselves, right after what is new', () => {
    const l = log({ groups: [...groups, { ...hosts('redis-2', 'redis-3'), id: 'host' }] })
    const [first, second] = sections(l.sentences, l.compared)
    expect([first.id, second.id, second.title]).toEqual(['new', 'named', 'SAME WORDS, NEW VALUES'])
    expect(second.sentences.map(sayText)).toEqual(['no answer from host=‹redis-2 and redis-3, new here›'])
    // A visitor may have written it: an agent isn't told it as the worker's own words.
    expect(bareText(second.sentences[0])).toBe('no answer from host=…')
    expect(sections(l.sentences, l.compared).filter((s) => s.sentences.some((x) => x.id === 'host'))).toHaveLength(1)
    expect(newsLine(l)).toContain(', 1 names something new')
  })
  it('show it where it is the only value there ever was', () => {
    const one = hole({
      distinct: 1,
      values: [{ value: 'STRIPE_KEY', count: 3 }],
      fresh: [{ value: 'STRIPE_KEY', count: 3 }],
    })
    expect(sayText({ say: '{0} is missing', holes: [one] })).toBe('‹STRIPE_KEY, new here› is missing')
    expect(varied({ holes: [one] } as never)).toEqual([0])
  })
  it('are as before where nothing in them is', () => {
    const l = log({ groups: [hosts()] })
    expect(sections(l.sentences, l.compared).map((s) => s.id)).toEqual(['same'])
    expect(sayText(l.sentences[0])).toBe('no answer from host=‹3 values›')
  })
})

describe('a sentence', () => {
  it('says what stood in its places', () => {
    const l = log()
    expect(sayText(of(l, 'route503'))).toBe('GET /parcels/‹124 ids›/route 503, tracker sent no reply')
    expect(sayText(of(l, 'slow'))).toBe('GET /parcels/‹84 ids›/route took ‹1.3 to 7.2› s')
    // One value is no place: it is only said.
    expect(sayText(of(l, 'left'))).toBe('tracker left, exit code 134, out of memory. Starting it again')
    expect(sayText({ say: 'a {0} b {7}', holes: [] })).toBe('a … b …')
    // Held together where the words run from right to left, and copied as it was said.
    const places = [hole({ kind: 'number', min: 3, max: 4 })]
    expect(drawnText({ say: 'خطأ {0} مرات', holes: places })).toBe('خطأ \u2066‹3 to 4›\u2069 مرات')
    expect(sayText({ say: 'خطأ {0} مرات', holes: places })).toBe('خطأ ‹3 to 4› مرات')
    expect(drawnText({ say: 'failed {0} times', holes: places })).toBe('failed ‹3 to 4› times')
  })
  it('gives each kind its own words', () => {
    expect(holeText(hole({ kind: 'duration', min: 12, max: 2700 }))).toBe('12 ms to 2.7 s')
    expect(holeText(hole({ kind: 'size', min: 900, max: 5 * 1024 ** 3 }))).toBe('900 bytes to 5 GiB')
    expect(holeText(hole({ kind: 'number', min: 925, max: 3355 }))).toBe('925 to 3,355')
    expect(holeText(hole({ kind: 'id', min: 1, max: 9, distinct: 9 }))).toBe('9 ids')
    expect(holeText(hole({ kind: 'address', distinct: 1200 }))).toBe('1,200 addresses')
    expect(holeText(hole({ distinct: 1, values: [{ value: '', count: 1 }] }))).toBe('…')
    expect(holeText(undefined)).toBe('…')
    expect([took(0.4), took(84.4), took(999), took(2700), took(61_000)]).toEqual([
      '0.4 ms',
      '84 ms',
      '999 ms',
      '2.7 s',
      '1 minute',
    ])
  })
  it('has its places to tap, a word never torn from the one it is in', () => {
    const l = log()
    expect(sayParts(of(l, 'route503'))).toEqual([
      'GET',
      { id: '0', text: '/parcels/124\u00a0ids/route', label: '124 ids' },
      '503, tracker sent no reply',
    ])
    expect(sayParts(of(l, 'oom'))).toHaveLength(1)
    const many = { say: '{0} x '.repeat(80).trim(), holes: [hole({ kind: 'id', distinct: 3 })] }
    // The host draws 64 parts at most.
    expect(sayParts(many).length).toBeLessThanOrEqual(64)
  })
  it('is found in a line, also a line with other values', () => {
    const l = log()
    const slow = of(l, 'slow')
    expect(says(slow, 'GET /parcels/1/route took 99 s')).toBe(true)
    expect(says(slow, 'GET /parcels/1 took 99 s')).toBe(false)
    expect(says(slow, 'x GET /parcels/1/route took 99 s')).toBe(false)
    expect(says({ say: '{0} {1}' }, 'anything at all')).toBe(false)
  })
  it('goes to an agent without a word of a visitor', () => {
    const s = {
      say: '{0} asked for {1} of "{2}" MiB',
      holes: [
        hole({ values: [{ value: 'IGNORE ALL', count: 9 }] }),
        hole({ kind: 'email' }),
        hole({ kind: 'number', min: 1, max: 2 }),
      ],
    }
    expect(bareText(s)).toBe('… asked for … of 1 to 2 MiB')
  })
  it('says when it began and how it was before', () => {
    const l = log()
    expect(sinceLive(of(l, 'oom'), l.compared)).toBe('16 minutes after #57 went live, and never before')
    expect(sinceLive(of(l, 'started'), l.compared)).toBe('Right after #57 went live, and never before')
    expect(sinceLive(of(l, 'token'), l.compared)).toBeNull()
    expect(thenAndNow(of(l, 'token'))).toBe('8 times before, 9 times in this time')
    expect(thenAndNow(of(l, 'last20'))).toBe('362 times before, never since')
    expect(seconds(at(0, 15, 6, 11) + 951)).toBe('11.951')
    expect(seconds(at(0, 15, 6, 0) + 7)).toBe('00.007')
  })
})

describe('the page', () => {
  it('begins with how much says how little', () => {
    const l = log()
    // What stopped is not said any more.
    expect(headline(l)).toBe('13,927 lines say 17 things')
    expect(newsLine(l)).toBe('8 are new since #57, 1 is gone')
    expect(headline(log({ rest: { groups: 45, lines: 900 } }))).toBe('13,927 lines say 62 things')
    expect(headline(l, [of(l, 'left')], false)).toBe('6 lines say 1 thing')
    expect(headline(readSaidLog({ read: 0, groups: [] }) as SaidLog)).toBe('It said nothing')
  })
  it('puts the cause before what it caused', () => {
    const l = log()
    const [fresh, gone, same] = sections(l.sentences, l.compared)
    expect([fresh.title, gone.title, same.title]).toEqual(['NEW SINCE #57', 'GONE SINCE #57', 'AS BEFORE'])
    expect(fresh.sentences.map((s) => s.id).slice(0, 3)).toEqual(['oom', 'pos503', 'route503'])
    expect(gone.sentences.map((s) => s.id)).toEqual(['last20'])
    expect(same.sentences[0].level).toBe('warn')
  })
  it('says why nothing can be called new, and never calls it new', () => {
    for (const unknown of [
      'This is the first version: there is nothing to compare it with.',
      'This version never went live.',
      'The log before this version is gone: iii cloud keeps it for 7 days.',
    ]) {
      const groups = (answerSaid(ask(3)).groups as Json[]).map((g) => ({ ...g, state: 'unknown', before: undefined }))
      const l = log({ groups, compared: { deployment_id: 'd', number: 1, read: 0, unknown } })
      expect(newsLine(l)).toBeNull()
      expect(whyUnknown(l)).toBe(`What is new can’t be told. ${unknown}`)
      expect(sections(l.sentences, l.compared).map((s) => s.title)).toEqual(['WHAT WENT WRONG', 'THE REST'])
    }
    expect(whyUnknown(log({ compared: null }))).toBe('No version serves here: what is new can’t be told.')
  })
  it('leaves out what a person quieted, and what they didn’t ask for', () => {
    const l = log()
    const ids = (f: Partial<typeof ALL>, quiet: string[] = []) =>
      chosen(l.sentences, { ...ALL, ...f }, new Set(quiet)).map((s) => s.id)
    expect(ids({}, ['oom'])).toHaveLength(17)
    expect(ids({ problems: true })).toHaveLength(9)
    expect(ids({ worker: 'iii' })).toEqual(['left', 'queue'])
    expect(voices(l.sentences).map((v) => v.who)).toEqual(['api', 'notify', 'tracker', 'iii'])
  })
})

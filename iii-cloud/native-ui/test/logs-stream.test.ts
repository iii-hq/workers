/** Every line of a log: as it is written, back and forth, narrowed, and one line with what is around it. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { passes } from '../src/model/logs-feed'
import { type LogLine, readLogLine } from '../src/model/logs-lines'
import { app, called, DESK, FOLD, PHONE, read, TURNED, tagged, throughEvery, type Worker, worker } from './fake'
import { answerLog, LOGS, landed, ROLE, show } from './logs'
import { answer, at, iso, type Json, MINUTE, NOW, world } from './world'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const FOLLOW = 'iii-cloud::logs::follow'
const UNFOLLOW = 'iii-cloud::logs::unfollow'
const ON_LOG = 'iii-cloud::on-log'
const FATAL = 'FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory'

/** Lines written while a test runs, and what stands in the way of reading. */
interface Log {
  more: Json[]
  down: boolean
  /** The answers wait for it. */
  until?: Promise<void>
  /** What is said while a stream is being opened: iii cloud has it, and nobody heard it. */
  between?: Json[]
  /** The streams that the worker holds: one that starts again has none. */
  open?: Set<string>
}
function speaking(more: Worker['more'] = {}, log: Log = { more: [], down: false }): Worker {
  const cloud = world()
  return worker(cloud, {
    without: new Set(),
    more: {
      ...LOGS,
      [FOLLOW]: (p) => {
        log.open ??= new Set()
        if (log.open.has(String(p.follow_id))) throw new HostError('INVALID_REQUEST', 'follow_id is already following')
        log.open.add(String(p.follow_id))
        log.more.push(...(log.between?.splice(0) ?? []))
        return { follow_id: p.follow_id }
      },
      [UNFOLLOW]: (p) => ({ closed: !!log.open?.delete(String(p.follow_id)) }),
      'iii-cloud::api': (p) => {
        const q = (p.query ?? {}) as Json
        const said = answerLog(String(p.path), q)
        if (!said) return answer(cloud, 'GET', String(p.path), q)
        if (log.down) throw new HostError('CLOUD_UNREACHABLE', 'x')
        const page = said as { body: { lines?: Json[] } }
        if (page.body.lines && !q.cursor && !q.q)
          page.body.lines.unshift(
            ...log.more
              .filter((l) => String(l.time) >= String(q.since ?? '') && String(l.time) < String(q.until ?? '~'))
              .reverse(),
          )
        return log.until ? log.until.then(() => said) : said
      },
      ...more,
    },
  })
}
const written = (ms: number, message: string, more: Json = {}): Json => ({
  time: iso(NOW + ms),
  source: 'worker',
  worker: 'api',
  level: 'info',
  message,
  trace_id: null,
  ...more,
})
async function open(w: Worker, options: Parameters<typeof app>[1] = {}, params: Json = { id: 'cour-prod' }) {
  host = await app(w, options)
  await host.mount('logs', params as never)
  await host.tick(1000)
  if (!host.findAll('lines').length) await show(host, 'Every line')
  await host.tick(1500)
  await landed(host)
}
const rows = (): Json[] => host.items('lines') as Json[]
const dot = () => host.findAll('live-bar').length > 0 && host.prop('following-dot', 'visible') !== false
const texts = (): string[] => rows().flatMap((r) => (r.kind === 1 || r.kind === 3 ? [String(r.text)] : []))
/** The questions to the log search itself. */
const asked = (rest = ''): Json[] =>
  called(host, 'iii-cloud::api')
    .filter((p) => String(p.path).endsWith(`/environments/cour-prod/logs${rest}`))
    .map((p) => p.query as Json)
const say = (line: Json) =>
  host.emitObserved(ON_LOG, {
    follow_id: String(called(host, FOLLOW).slice(-1)[0].follow_id),
    environment_id: 'cour-prod',
    type: 'line',
    line,
  } as never)
const event = (more: Json) =>
  host.emitObserved(ON_LOG, {
    follow_id: String(called(host, FOLLOW).slice(-1)[0].follow_id),
    environment_id: 'cour-prod',
    ...more,
  } as never)

describe('as it is written', () => {
  it('says why a line that comes by itself has something hidden, until all is read again', async () => {
    for (const options of [PHONE, DESK]) {
      await open(speaking(), { env: options })
      say(written(2000, 'connected with pw=1'))
      await host.tick(1000)
      expect(read(host, 'unhidden')).toEqual([])
      say(written(3000, 'connected with [redacted]'))
      await host.tick(1000)
      expect(texts()).toContain('connected with [redacted]')
      expect(read(host, 'unhidden')).toEqual([
        'An older iii app gets new lines with secrets as [redacted]. Update it to read them whole.',
      ])
      // Read again, they are whole.
      await host.env({ visible: false })
      await host.tick(1000)
      await host.env({ visible: true })
      await host.tick(1500)
      expect(read(host, 'unhidden')).toEqual([])
      if (options === PHONE) host.dispose()
    }
  })
  it('says the worker’s own reason where it left out all the words, in place of the one for a secret', async () => {
    const why =
      '`.env` couldn’t be read whole, so a value kept there can’t be hidden: the words of the log are left out here. ' +
      'Update the iii app, or reload the page, to read them.'
    for (const options of [PHONE, DESK]) {
      await open(speaking(), { env: options })
      await say(written(2000, 'connected with [redacted]'))
      await host.tick(1000)
      expect(read(host, 'unhidden')[0]).toMatch(/^An older iii app/)
      await event({ type: 'line', line: written(3000, '[redacted]'), unhidden: why })
      await host.tick(1000)
      expect(texts().slice(-1)).toEqual(['[redacted]'])
      expect(read(host, 'unhidden')).toEqual([why.replace(/`/g, '')])
      // The file can be read again: the lines without words are still there, and so is why.
      await say(written(4000, 'connected with [redacted]'))
      await say(written(5000, 'tracker is back'))
      await host.tick(1000)
      expect(read(host, 'unhidden')).toEqual([why.replace(/`/g, '')])
      // Read again, all of them are whole.
      await host.env({ visible: false })
      await host.tick(1000)
      await host.env({ visible: true })
      await host.tick(1500)
      expect(read(host, 'unhidden')).toEqual([])
      if (options === PHONE) host.dispose()
    }
  })
  it('opens at the present: two pages, and then each line by itself', async () => {
    await open(speaking())
    expect(asked().slice(0, 2)).toEqual([
      { since: expect.any(String), until: iso(NOW + 2000) },
      { since: expect.any(String), until: iso(NOW + 2000), cursor: 'c100' },
    ])
    expect(host.prop('lines', 'anchor')).toBe('bottom')
    expect(called(host, FOLLOW)).toEqual([{ environment_id: 'cour-prod', follow_id: expect.any(String) }])
    expect(read(host, 'follows')).toEqual(['Live'])
    await say(written(3000, 'tracker is back', { level: 'warn' }))
    await say(written(3000, 'tracker is back', { level: 'warn' }))
    await host.tick(400)
    expect(texts().filter((t) => t === 'tracker is back')).toHaveLength(1)
    expect(rows().slice(-1)[0]).toMatchObject({ text: 'tracker is back', sec: '03.000' })
  })
  it('puts lines that come a little out of step in their order', async () => {
    await open(speaking())
    await say(written(3002, 'then this'))
    await say(written(3001, 'first this'))
    await host.tick(400)
    expect(texts().slice(-2)).toEqual(['first this', 'then this'])
  })
  it('counts what comes while a person reads further up, and goes there', async () => {
    await open(speaking())
    // The first page is a few rows, all in sight; over the next one a person goes up.
    await host.emit('lines', 'startReached')
    await host.tick(800)
    expect(read(host, 'follows')).toEqual(['Live'])
    await host.emit('lines', 'startReached')
    await host.tick(800)
    const before = rows().length
    await say(written(3000, 'one'))
    await say(written(3100, 'two'))
    await host.tick(1200)
    expect(rows()).toHaveLength(before)
    expect(read(host, 'waits')).toEqual(['2 new lines'])
    expect(read(host, 'live')).toEqual(['Go live'])
    // It says that it is live only of the newest.
    expect([read(host, 'follows'), dot()]).toEqual([['Earlier lines'], false])
    await host.press('live')
    await host.tick(1500)
    await landed(host)
    expect(tagged(host, 'pause')).toHaveLength(1)
    expect(read(host, 'follows')).toEqual(['Live'])
    expect(host.prop('lines', 'anchor')).toBe('bottom')
  })
  it('opens at the newest where the list is drawn at its top first and asks for older ones on its way', async () => {
    host = await app(speaking())
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(1000)
    if (!host.findAll('lines').length) await show(host, 'Every line')
    await host.tick(500)
    /** For older ones: each goes on from where another ended. */
    const back = () => asked().filter((q) => q.cursor).length
    const [had, drawn] = [back(), rows().length]
    expect(drawn).toBeGreaterThan(20)
    // Drawn at the top.
    await host.emit('lines', 'startReached')
    await host.tick(1500)
    expect([back(), rows().length]).toEqual([had, drawn])
    // Not there yet, and it doesn't say that it is.
    expect([read(host, 'follows'), dot()]).toEqual([['Connecting…'], false])
    // At its end: now it is live, and what the list asked for is read without anybody having left.
    await host.emit('lines', 'endReached')
    expect([read(host, 'follows'), dot(), back()]).toEqual([['Live'], true, had])
    await host.tick(1500)
    expect(back()).toBeGreaterThan(had)
    expect(rows().length).toBeGreaterThan(drawn)
    expect(read(host, 'follows')).toEqual(['Live'])
    await say(written(3000, 'the newest'))
    await host.tick(800)
    expect(texts().slice(-1)).toEqual(['the newest'])
    expect(tagged(host, 'pause')).toHaveLength(1)
  })
  it('is made with its first lines in it, each time it begins', async () => {
    const log: Log = { more: [], down: true }
    await open(speaking({}, log))
    const empty = host.find('lines').id
    log.down = false
    await host.press('retry')
    await host.tick(1500)
    const first = host.find('lines').id
    expect([first === empty, rows().length > 20]).toEqual([false, true])
    await host.press('search')
    await host.type('search-field', 'parcels')
    await host.tick(1500)
    expect([host.find('lines').id === first, rows().length > 5]).toEqual([false, true])
  })
  it('doesn’t say that it is live where the list never came to its end, and offers the way there', async () => {
    host = await app(speaking())
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(1000)
    if (!host.findAll('lines').length) await show(host, 'Every line')
    await host.tick(5000)
    expect([read(host, 'follows'), dot(), read(host, 'live')]).toEqual([['Earlier lines'], false, ['Go live']])
    const before = host.find('lines').id
    await host.press('live')
    await host.tick(1500)
    await landed(host)
    expect(host.find('lines').id).not.toBe(before)
    expect(read(host, 'follows')).toEqual(['Live'])
  })
  it('stays live over a few lines that are all in sight, though the list asks for older ones', async () => {
    await open(speaking())
    await host.press('search')
    await host.type('search-field', 'FATAL')
    await host.submit('search-field')
    await host.tick(1500)
    await landed(host)
    expect(rows().length).toBeLessThan(20)
    await host.emit('lines', 'startReached')
    await host.tick(1500)
    expect(read(host, 'follows')).toEqual(['Live'])
  })
  /** How many streams were asked for, each by its name, and how many were let go. */
  const streams = () => [new Set(called(host, FOLLOW).map((p) => p.follow_id)).size, called(host, UNFOLLOW).length]
  /** So much news of the environment, each with something else in it, and what the page showed at each half of a second. */
  async function news(w: Worker, times: number, told = true): Promise<number[]> {
    const drawn: number[] = []
    for (let i = 0; i < times; i++) {
      const q = w.cloud.days['cour-prod'][95]
      Object.assign(q, { requests: q.requests + 40 })
      Object.assign(w.cloud.projects[0].envs[0], { health: i % 2 ? 'healthy' : 'degraded' })
      if (told) await host.emitObserved('iii-cloud::on-change', { kind: 'deploy' })
      for (let n = 0; n < 6; n++) {
        await host.tick(told ? 250 : 6000)
        drawn.push(rows().length)
      }
    }
    return drawn
  }
  it('stays as it is whatever is new of its environment: the same list, its place, and the one stream', async () => {
    for (const env of [PHONE, DESK]) {
      const w = speaking()
      await open(w, { env })
      const [list, had, read0] = [host.find('lines').id, [...rows()], asked().length]
      const summaries = () => called(host, 'iii-cloud::api').filter((p) => /summary$/.test(String(p.path))).length
      const before = summaries()
      expect([...new Set(await news(w, 10))]).toEqual([had.length])
      // It was news: the page read it each time.
      expect(summaries()).toBeGreaterThanOrEqual(before + 10)
      expect([host.find('lines').id, asked().length]).toEqual([list, read0])
      expect(rows()).toEqual(had)
      expect(streams()).toEqual([1, 0])
      // Who went up to read stands where they stood, and what comes waits for them.
      for (let i = 0; i < 3; i++) {
        await host.emit('lines', 'startReached')
        await host.tick(1500)
      }
      expect(read(host, 'follows')).toEqual(['Earlier lines'])
      const up = [...rows()]
      await say(written(9000, 'while they read'))
      expect([...new Set(await news(w, 10))]).toEqual([up.length])
      expect([host.find('lines').id, rows(), read(host, 'waits')]).toEqual([list, up, ['1 new line']])
      expect(streams()).toEqual([1, 0])
      if (env === PHONE) host.dispose()
    }
  })
  it('stays paused where it is, also when its environment is read again by itself and has more requests', async () => {
    const w = speaking()
    await open(w)
    await host.press('pause')
    for (let i = 0; i < 3; i++) {
      await host.emit('lines', 'startReached')
      await host.tick(1500)
    }
    const [list, had] = [host.find('lines').id, [...rows()]]
    expect([...new Set(await news(w, 5, false))]).toEqual([had.length])
    expect([host.find('lines').id, rows(), read(host, 'follows')]).toEqual([list, had, ['Paused at']])
    expect(streams()).toEqual([1, 0])
  })
  it('hears again after a worker that started anew before anybody noticed', async () => {
    for (const env of [PHONE, DESK]) {
      const log: Log = { more: [], down: false }
      await open(speaking({}, log), { env })
      // It has no stream now, and says nothing. The app's own connection stood all the time.
      log.open = new Set()
      log.more.push(written(3000, 'after it came back'))
      await host.tick(20_000)
      expect(texts()).not.toContain('after it came back')
      await host.tick(12_000)
      await landed(host)
      expect(texts().slice(-1)).toEqual(['after it came back'])
      expect([streams(), log.open.size, read(host, 'follows')]).toEqual([[2, 1], 1, ['Live']])
      await say(written(host.clock - NOW, 'and by itself'))
      await host.tick(500)
      expect(texts().slice(-1)).toEqual(['and by itself'])
      // One that is there is left as it is, and nothing is read for it.
      const [list, had] = [host.find('lines').id, asked().length]
      await host.tick(5 * MINUTE)
      expect([streams(), host.find('lines').id, asked().length]).toEqual([[2, 1], list, had])
      if (env === PHONE) host.dispose()
    }
  })
  it('loses no line that is said between the reading and the stream, also with a clock that is behind', async () => {
    const log: Log = { more: [], down: false, between: [written(9000, 'said as it opened')] }
    await open(speaking({}, log))
    await host.tick(1500)
    expect(texts().filter((t) => t === 'said as it opened')).toHaveLength(1)
    await say(written(9500, 'and then'))
    await host.tick(500)
    await host.env({ online: false })
    await host.tick(4000)
    log.open = new Set()
    log.between = [written(18_000, 'said as it came back')]
    await host.env({ online: true })
    await host.tick(2500)
    expect(texts().slice(-2)).toEqual(['and then', 'said as it came back'])
    expect(JSON.stringify(rows())).not.toContain('may be missing')
  })
  it('says that some may be missing where it couldn’t look for them, until it could', async () => {
    const log: Log = { more: [], down: false, between: [written(1500, 'said as it opened')] }
    host = await app(speaking({}, log))
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(500)
    if (!host.findAll('lines').length) await show(host, 'Every line')
    await host.tick(400)
    expect([rows().length > 20, called(host, FOLLOW).length]).toEqual([true, 1])
    await landed(host)
    log.down = true
    await host.tick(1500)
    expect(JSON.stringify(rows())).toContain('Some lines may be missing here')
    log.down = false
    await host.tick(31_000)
    expect(texts()).toContain('said as it opened')
    expect(JSON.stringify(rows())).not.toContain('may be missing')
  })
  it('reads all that answers another filter, where the first try failed and lines came by themselves', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    log.down = true
    await host.press('problems')
    await host.tick(1500)
    await say(written(host.clock - NOW, 'the bank refused it', { level: 'error' }))
    await host.tick(500)
    expect(texts()).toEqual(['the bank refused it'])
    log.down = false
    await host.tick(31_000)
    await landed(host)
    expect(texts().length).toBeGreaterThan(3)
  })
  it('reads what fell into a hole on the way down, for who went up before it was looked for', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    log.open = new Set()
    // The stream is opened again after half a minute, and what was said just before it was heard by nobody.
    while (streams()[0] < 2) await host.tick(100)
    const after = written(34_000, 'heard after it')
    log.more.push(written(33_000, 'in the hole'), after)
    await say(after)
    await host.tick(400)
    expect([texts().slice(-1), texts().includes('in the hole')]).toEqual([['heard after it'], false])
    await host.emit('lines', 'startReached')
    await host.tick(2000)
    expect([texts().includes('in the hole'), read(host, 'follows')]).toEqual([false, ['Earlier lines']])
    await host.emit('lines', 'endReached')
    await host.tick(2500)
    expect(texts().slice(-2)).toEqual(['in the hole', 'heard after it'])
    expect(read(host, 'follows')).toEqual(['Live'])
  })
  it('stays the same list when the worker is back, with what was said meanwhile under it', async () => {
    for (const env of [PHONE, DESK]) {
      const log: Log = { more: [], down: false }
      await open(speaking({}, log), { env })
      const [list, had] = [host.find('lines').id, [...rows()]]
      await host.env({ online: false })
      await host.tick(4000)
      log.open = new Set()
      log.more.push(...[1, 2, 3].map((i) => written(3000 + i, `meanwhile ${['one', 'two', 'three'][i - 1]}`)))
      await host.env({ online: true })
      await host.tick(2500)
      // Who stood further up in it, which no list says, reads on where they were.
      expect([host.find('lines').id, rows().slice(0, had.length)]).toEqual([list, had])
      expect(texts().slice(-3)).toEqual(['meanwhile one', 'meanwhile two', 'meanwhile three'])
      expect(read(host, 'follows')).toEqual(['Live'])
      if (env === PHONE) host.dispose()
    }
  })
  it('asks twice a minute while iii cloud can’t be read, however often its end is in sight, and then has it all', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    await host.env({ online: false })
    await host.tick(5000)
    log.down = true
    await host.env({ online: true })
    await host.tick(1000)
    const had = asked().length
    for (let i = 0; i < 60; i++) {
      // As Android draws it: a list at its end says so again for each row more.
      await say(written(host.clock - NOW, `heard ${i % 2 ? 'left' : 'right'} ${i}`))
      await host.emit('lines', 'endReached')
      await host.tick(1000)
    }
    expect(asked().length - had).toBeLessThanOrEqual(2)
    expect(JSON.stringify(rows()).split('Some lines may be missing here')).toHaveLength(2)
    log.down = false
    log.more.push(written(4000, 'while it was away'))
    await host.tick(31_000)
    expect(texts()).toContain('while it was away')
    expect(JSON.stringify(rows())).not.toContain('may be missing')
  })
  it('doesn’t ask for a stream that iii cloud ended, and reads nothing over a log that is paused', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    await event({ type: 'end', reason: 'not_allowed' })
    log.open = new Set()
    const had = asked().length
    await host.tick(2 * MINUTE)
    expect([called(host, FOLLOW).length, asked().length > had + 10]).toEqual([1, true])
    host.dispose()
    await open(speaking({}, log))
    await host.env({ online: false })
    log.down = true
    await host.env({ online: true })
    await host.tick(1500)
    await host.press('pause')
    const [list, all, before] = [host.find('lines').id, [...rows()], asked().length]
    log.down = false
    await host.tick(2 * MINUTE)
    expect([host.find('lines').id, rows(), asked().length]).toEqual([list, all, before])
  })
  it('reads by itself what couldn’t be read as it opened', async () => {
    const log: Log = { more: [], down: true }
    await open(speaking({}, log))
    expect([rows().length, tagged(host, 'lines-failed').length]).toEqual([0, 1])
    log.down = false
    await host.tick(31_000)
    await landed(host)
    expect([rows().length > 20, tagged(host, 'lines-failed'), read(host, 'follows')]).toEqual([true, [], ['Live']])
  })
  it('keeps its lines while the worker was away, until the new ones are there, and none is lost', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    const [list, had] = [host.find('lines').id, rows().length]
    await host.env({ online: false })
    await host.tick(5000)
    log.more.push(written(4000, 'while it was away'))
    let answer = () => {}
    log.until = new Promise((go) => {
      answer = go
    })
    await host.env({ online: true })
    await host.tick(500)
    // One comes by itself before the answer is there.
    await say(written(host.clock - NOW, 'as it came back'))
    await host.tick(1500)
    expect([host.find('lines').id, rows().length]).toEqual([list, had])
    answer()
    await host.tick(1500)
    await landed(host)
    expect(texts().slice(-2)).toEqual(['while it was away', 'as it came back'])
    expect([host.find('lines').id === list, read(host, 'follows')]).toEqual([true, ['Live']])
    expect(called(host, FOLLOW)).toHaveLength(2)
  })
  it('keeps them too where they can’t be read again, says that some may be missing, and tries again', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    const had = rows().length
    await host.env({ online: false })
    await host.tick(5000)
    log.down = true
    await host.env({ online: true })
    await host.tick(1500)
    expect(rows().length).toBeGreaterThanOrEqual(had)
    expect(read(host, 'lines-old')[0]).toMatch(/^Couldn’t read more: iii cloud can’t be reached/)
    await say(written(host.clock - NOW, 'as it came back'))
    await host.tick(500)
    expect(JSON.stringify(rows())).toContain('Some lines may be missing here')
    log.down = false
    log.more.push(written(4000, 'while it was away'))
    await host.press('more')
    await host.tick(1500)
    expect([texts().includes('while it was away'), tagged(host, 'lines-old')]).toEqual([true, []])
    expect(JSON.stringify(rows())).not.toContain('may be missing')
  })
  it.each(['problems', 'voice:api'])('keeps its lines for a moment where %s is pressed, and no longer', async (tag) => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    const [list, had] = [host.find('lines').id, [...rows()]]
    let answer = () => {}
    log.until = new Promise((go) => {
      answer = go
    })
    await host.press(tag)
    await host.tick(700)
    expect([host.find('lines').id, rows().length]).toEqual([list, had.length])
    // They don't answer it: where the new ones take their time, it says that it reads.
    await host.tick(500)
    expect([rows().length, tagged(host, 'lines-reading').length]).toEqual([0, 1])
    answer()
    await host.tick(1500)
    expect(rows().length).toBeGreaterThan(0)
    expect(rows()).not.toEqual(had)
    // Where they can't be read, none of the old ones stands there as if it answered.
    log.until = undefined
    log.down = true
    await host.press(tag)
    await host.tick(500)
    expect([rows().length, tagged(host, 'lines-failed').length]).toEqual([0, 1])
  })
  it('stands still when it is asked to', async () => {
    await open(speaking())
    await host.press('pause')
    await say(written(3000, 'one'))
    await host.tick(1200)
    expect(texts()).not.toContain('one')
    expect(read(host, 'follows')).toEqual(['Paused at'])
    // Since when, by the newest line at hand, whatever comes after it.
    expect(host.prop('paused-at', 'at')).toBe(rows().slice(-1)[0].at)
    expect(read(host, 'waits')).toEqual(['1 new line'])
    expect(read(host, 'live')).toEqual(['Go live'])
    expect(host.prop('live', 'keys')).toBeUndefined()
  })
  it('says how many were missed on the way', async () => {
    await open(speaking())
    await event({ type: 'gap', missed: 12 })
    await say(written(9000, 'after'))
    await host.tick(500)
    expect(rows().map((r) => r.text)).toContain('12 lines were missed here')
  })
  it('shows the newest of a flood, and says how many went by', async () => {
    await open(speaking())
    for (let i = 0; i < 260; i++) await say(written(3000 + i, `flood ${'abcdefghijklmnopqrstuvwxyz'[i % 26]}${i}`))
    await host.tick(600)
    expect(rows().some((r) => /lines went by too fast to show$/.test(String(r.text)))).toBe(true)
  })
  it('is opened again each time iii cloud ends it, for hours: live, the same list, and no line lost or told twice', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    const [list, had] = [host.find('lines').id, asked().length]
    const words = ['one', 'two', 'three', 'four', 'five', 'six', 'seven', 'eight', 'nine', 'ten', 'eleven', 'twelve']
    for (const word of words) {
      await host.tick(5 * MINUTE - 3000)
      const heard = written(host.clock - NOW, `heard ${word}`)
      // This one came to the log as the stream was over.
      log.more.push(heard, written(host.clock - NOW + 500, `missed ${word}`))
      await say(heard)
      await host.tick(500)
      log.open = new Set()
      const [foot, n] = [read(host, 'live-bar'), rows().length]
      await event({ type: 'end', reason: 'stream_ended' })
      // Nobody sees it.
      for (let i = 0; i < 25; i++) {
        await host.tick(100)
        expect([word, read(host, 'live-bar'), rows().length >= n]).toEqual([word, foot, true])
      }
      expect([word, read(host, 'follows')]).toEqual([word, ['Live']])
    }
    expect(texts().filter((t) => /^(heard|missed) /.test(t))).toEqual(
      words.flatMap((w) => [`heard ${w}`, `missed ${w}`]),
    )
    expect([host.find('lines').id, streams()[0], log.open?.size]).toEqual([list, 13, 1])
    // Two readings for each new stream, and none in between.
    expect(asked().length - had).toBeLessThanOrEqual(2 * 12)
  })
  it.each([
    'stream_ended',
    'time_limit',
    'unreachable',
  ])('asks for a stream less and less where each ends at once (%s), and has every line all the same', async (reason) => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    const opened: number[] = []
    let said = 0
    const second = async (ends: boolean) => {
      if (streams()[0] > opened.length) opened.push(host.clock)
      else if (ends && host.clock - opened[opened.length - 1] === 1000) {
        log.open = new Set()
        await event({ type: 'end', reason })
      }
      if (host.clock % 60_000 === 0)
        log.more.push(written(host.clock - NOW, `minute ${'abcdefghijklmnopqrstuvwxyz'[said++]}`))
      await host.tick(1000)
    }
    for (let i = 0; i < 20 * 60; i++) await second(true)
    const pauses = opened.slice(1).map((t, i) => Math.round((t - opened[i]) / 1000))
    // Each about twice the one before it, five minutes at most.
    expect(pauses.slice(0, 7).map((s, i) => s >= Math.min(300, 5 * 2 ** i))).toEqual(Array(7).fill(true))
    expect(pauses.length).toBeLessThanOrEqual(10)
    expect(read(host, 'follows')).toEqual(['Live, every 5 s'])
    const told = texts().filter((t) => t.startsWith('minute '))
    expect([told.length, new Set(told).size]).toEqual([said, said])
    // One that stays is live again, and what comes after it begins with no pause.
    for (let i = 0; i < 6 * 60; i++) await second(false)
    expect(read(host, 'follows')).toEqual(['Live'])
    const n = streams()[0]
    log.open = new Set()
    await event({ type: 'end', reason })
    await host.tick(500)
    expect([streams()[0], read(host, 'follows')]).toEqual([n + 1, ['Live']])
  })
  it('waits before the next one also where a stream ends before the worker answered that it began', async () => {
    await open(speaking({ [FOLLOW]: () => new Promise(() => {}) }))
    let ended = 0
    for (let i = 0; i < 4 * 60; i++) {
      if (streams()[0] > ended) {
        ended = streams()[0]
        await event({ type: 'end', reason: 'stream_ended' })
      }
      await host.tick(500)
    }
    expect([ended >= 2, ended <= 6]).toEqual([true, true])
  })
  it('asks from the last line it heard on, counts none of the ones that are there, and waits for nothing it left', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    await host.tick(2 * MINUTE)
    const last = written(host.clock - NOW, 'the last one heard')
    log.more.push(last)
    await say(last)
    await host.tick(500)
    await host.press('pause')
    await event({ type: 'end', reason: 'not_allowed' })
    await host.tick(6000)
    expect(asked().slice(-1)[0].since).toBe(iso(Date.parse(String(last.time)) - 20_000))
    expect(tagged(host, 'waits')).toEqual([])
    host.dispose()
    // The pause before another stream is over with the page: coming back opens one, and no second.
    await open(speaking({}, { more: [], down: false }))
    await event({ type: 'end', reason: 'stream_ended' })
    await host.env({ visible: false })
    await host.tick(500)
    await host.env({ visible: true })
    await host.tick(20_000)
    expect(streams()[0]).toBe(2)
  })
  it('finds a line that came late to the log, where it is asked for every few seconds', async () => {
    const log: Log = { more: [], down: false }
    await open(speaking({}, log))
    await event({ type: 'end', reason: 'not_allowed' })
    log.more.push(written(3000, 'on time'))
    await host.tick(6000)
    expect(texts().slice(-1)).toEqual(['on time'])
    log.more.push(written(2000, 'of another worker, and late'))
    await host.tick(12_000)
    expect(texts().slice(-2)).toEqual(['of another worker, and late', 'on time'])
    expect(JSON.stringify(rows())).not.toContain('missed here')
  })
  it('is asked for every few seconds where the worker can’t stream it, or stops', async () => {
    const log: Log = { more: [], down: false }
    const w = speaking({}, log)
    w.without = new Set([FOLLOW])
    await open(w)
    expect(read(host, 'follows')).toEqual(['Live, every 5 s'])
    log.more.push(written(4000, 'late but here'))
    await host.tick(6000)
    expect(texts().slice(-1)).toEqual(['late but here'])
    expect(asked().slice(-1)[0].since).toBeTruthy()
    host.dispose()
    await open(speaking({}, log))
    await event({ type: 'end', reason: 'too_many' })
    await host.tick(100)
    expect(read(host, 'follows')).toEqual(['Live, every 5 s'])
  })
  it('is opened again when half an hour is over', async () => {
    await open(speaking())
    await host.tick(30 * MINUTE)
    await event({ type: 'end', reason: 'time_limit' })
    await host.tick(500)
    await landed(host)
    expect(streams()[0]).toBe(2)
    expect(read(host, 'follows')).toEqual(['Live'])
  })
  it('holds no stream while nobody looks, nor for a stopped one', async () => {
    await open(speaking())
    await host.env({ visible: false })
    await host.tick(100)
    expect(called(host, UNFOLLOW)).toHaveLength(1)
    await host.env({ visible: true })
    await host.tick(1500)
    expect(called(host, FOLLOW)).toHaveLength(2)
    await show(host, 'In short')
    await host.tick(100)
    expect(called(host, UNFOLLOW)).toHaveLength(2)
    host.dispose()
    await open(speaking(), {}, { id: 'cour-stg' })
    expect(called(host, FOLLOW)).toEqual([])
    expect(read(host, 'follows')).toEqual(['It is stopped'])
    expect(read(host, 'no-lines')[1]).toBe('It is stopped: nobody is there to speak.')
  })
})

describe('what stands between the lines', () => {
  it('is a bar for what is usual, and words for what happened', async () => {
    await open(speaking())
    await host.press('trouble-before')
    await host.tick(1500)
    const [usual, quiet] = [rows().filter((r) => r.kind === 2), rows().filter((r) => r.isNote)]
    expect(quiet.map((r) => String(r.text))).toContain('tracker said nothing for 20 seconds')
    // Only how many stands beside the bar; its words are for who can't see it.
    for (const r of usual) {
      expect(r.times).toMatch(/^[\d,]+$/)
      expect(r.text).toMatch(/usual lines from/)
      expect((r.counts as number[]).length).toBe((r.hues as unknown[]).length)
    }
    expect(usual.length).toBeGreaterThan(1)
  })
  it('is less than the line that broke it, which stands larger on every width', async () => {
    for (const env of [{}, FOLD, DESK]) {
      await open(speaking(), { env })
      await host.press('trouble-before')
      await host.tick(1500)
      const big = rows().filter((r) => r.role === ROLE.title)
      expect(big.map((r) => r.text)).toEqual([FATAL])
      // The catalogue's row has one size: it has a row of its own, and so has every line of a desk.
      expect([big[0].kind, big[0].desk]).toEqual([3, env === DESK])
      expect(rows().some((r) => r.kind === 1)).toBe(env !== DESK)
      await host.itemPress('lines', String(big[0].key), 'line-row')
      await host.tick(500)
      expect(read(host, 'line-text')).toEqual([FATAL])
      if (env !== DESK) host.dispose()
    }
  })
})

describe('further back', () => {
  it('goes on page by page, and keeps no more than a few', async () => {
    await open(speaking())
    const oldest = () => Number(rows()[0].at)
    let had = oldest()
    for (let i = 0; i < 8; i++) {
      // Nothing to press: it is asked for as the first lines come into view, whatever is written meanwhile.
      expect([host.findAll('older').length, host.prop('lines', 'anchor')]).toEqual([0, 'bottom'])
      await host.emit('lines', 'startReached')
      await say(written(5000 + i, `worked ${i}`))
      await host.tick(800)
      expect(oldest()).toBeLessThanOrEqual(had)
      had = oldest()
    }
    expect(asked().filter((q) => q.cursor).length).toBeGreaterThan(8)
    // The newest were let go: the list doesn’t run to its end when they come back.
    await host.emit('lines', 'endReached')
    expect(host.prop('lines', 'anchor')).toBe('top')
    await host.tick(800)
    const seen = rows().reduce((n, r) => n + (r.kind === 2 ? 1 : 0), 0)
    expect(seen).toBeGreaterThan(0)
  })
  it('loses no line and shows none twice on the way there and back', async () => {
    await open(speaking(), {}, { id: 'cour-prod', from: at(0, 15, 6), to: at(0, 15, 8) })
    // Looking for something, each line is a row.
    await host.press('search')
    await host.type('search-field', 'parcels')
    await host.tick(1500)
    for (let i = 0; i < 3; i++) {
      await host.emit('lines', 'endReached')
      await host.tick(600)
    }
    await host.press('older')
    await host.tick(600)
    const times = rows().flatMap((r) => (r.kind === 1 ? [Number(r.at)] : []))
    expect(times).toEqual([...times].sort((a, b) => a - b))
    const expected = (
      answerLog('/teams/acme/environments/cour-prod/logs', {
        q: 'parcels',
        since: iso(times[0]),
        until: iso(times[times.length - 1] + 1),
      }) as { body: { lines: Json[]; next_cursor: string | null } }
    ).body
    expect(times.length).toBeGreaterThan(100)
    expect(texts().slice(-expected.lines.length)).toEqual(expected.lines.map((l) => String(l.message)).reverse())
  })
})

describe('the hours above', () => {
  it('open the log right before what went wrong, and walk from one trouble to the next', async () => {
    await open(speaking())
    expect(read(host, 'standing')).toEqual(['In the last 3 hours', 'It went wrong 6 times'])
    // The name of the chart says the same as the words under it.
    expect(host.prop('hours-above', 'a11yLabel')).toBe('What went wrong, bar by bar: it went wrong 6 times')
    expect(host.prop('standing-title', 'size')).toBe(28)
    expect((host.prop('hours-above', 'series') as unknown[][])[0]).toHaveLength(72)
    await host.press('trouble-before')
    await host.tick(1500)
    expect(read(host, 'standing').slice(-1)[0]).toBe('tracker ran out of memory, the 6th time')
    expect(read(host, 'standing')[0]).toMatch(/^\d+ errors, \d+ warnings? and \d+ other lines$/)
    expect(texts().slice(0, 4)).toContain(FATAL)
    expect(host.prop('lines', 'anchor') ?? 'top').toBe('top')
    expect(read(host, 'follows')).toEqual(['Paused at'])
    const stood = host.prop('hours-above', 'selected') as number
    await host.press('trouble-before')
    await host.tick(1500)
    expect(host.prop('hours-above', 'selected')).toBeLessThan(stood)
    await host.press('trouble-after')
    await host.tick(1500)
    expect(host.prop('hours-above', 'selected')).toBe(stood)
    await host.select('hours-above', 3)
    await host.tick(1000)
    // The bars end with the stretch the present is in.
    expect(asked().slice(-1)[0].since).toBe(iso(at(0, 12, 20)))
  })
  it('say how often it went wrong only once all of them were read', async () => {
    const w = speaking()
    const api = w.more['iii-cloud::api']
    w.more['iii-cloud::api'] = (p, h) =>
      String(p.path).endsWith('/logs/histogram') && (p.query as Json).since === iso(at(0, 13))
        ? new Promise(() => undefined)
        : api(p, h)
    await open(w)
    expect(read(host, 'standing-title')).toEqual(['Reading these hours…'])
    expect((host.prop('hours-above', 'series') as unknown[][])[0]).toContain(null)
  })
  it('stand at the moment a person came from', async () => {
    await open(speaking(), {}, { id: 'cour-prod', from: at(0, 14, 0), to: at(0, 14, 15) })
    expect(asked()[0].since).toBe(iso(at(0, 14, 0)))
    expect(called(host, FOLLOW)).toEqual([])
    await host.press('to-now')
    await host.tick(1500)
    expect(called(host, FOLLOW)).toHaveLength(1)
  })
})

describe('what a person asks for', () => {
  it('is asked of iii cloud: problems, one voice, iii itself, words, a request', async () => {
    await open(speaking())
    const last = async (act: () => Promise<void>) => {
      await act()
      await host.tick(1500)
      return asked()
        .filter((q) => !q.cursor)
        .slice(-1)[0]
    }
    expect(tagged(host, 'voice:')).toEqual(['api', 'notify', 'tracker', 'iii'])
    expect(await last(() => host.press('problems'))).toMatchObject({ level: 'warn' })
    expect(texts().every((t) => !/ 20[0-2] in /.test(t))).toBe(true)
    expect(await last(() => host.press('voice:tracker'))).toMatchObject({ level: 'warn', worker: 'tracker' })
    expect(called(host, FOLLOW).slice(-1)[0]).toMatchObject({ worker: 'tracker' })
    await host.press('problems')
    expect(await last(() => host.press('voice:iii'))).toMatchObject({ source: 'engine' })
    await host.press('voice:iii')
    await host.press('search')
    expect(await last(() => host.type('search-field', 'push service'))).toMatchObject({ q: 'push service' })
    // The words stay when the view changes.
    await host.submit('search-field')
    await show(host, 'In short')
    await host.tick(500)
    expect(read(host, 'words')).toEqual(['“push service”'])
    expect(called(host, 'iii-cloud::logs::said').slice(-1)[0]).toMatchObject({ search: 'push service' })
    await show(host, 'Every line')
    await host.tick(500)
    expect(texts().every((t) => t.includes('push service'))).toBe(true)
    const id = `${'0'.repeat(31)}7`
    await host.press('words')
    await host.press('search')
    const q = await last(() => host.type('search-field', id))
    expect(q).toMatchObject({ trace_id: id })
    expect(q.q).toBeUndefined()
    expect(read(host, 'no-lines').slice(0, 2)).toEqual(['Nothing here', `No line of this time has “${id}”.`])
    await host.press('all-lines')
    await host.tick(1500)
    expect(rows().length).toBeGreaterThan(20)
  })
  it('holds for the lines that come by themselves', async () => {
    await open(speaking())
    await host.press('problems')
    await host.tick(1500)
    await say(written(5000, 'all is well'))
    await say(written(5001, 'all is lost', { level: 'error' }))
    await host.tick(500)
    expect(texts()).not.toContain('all is well')
    expect(texts()).toContain('all is lost')
  })
  it('leaves out what was quieted, and counts it', async () => {
    await open(speaking(), { storage: { 'quiet cour-prod': ['slow'] } } as never)
    expect(texts().join()).not.toContain('/route took')
    expect(read(host, 'waits')[0]).toMatch(/^\d+ quiet$/)
  })
})

describe('one line', () => {
  const pick = async (text: string) => {
    const row = rows().find((r) => r.text === text) as Json
    await host.itemPress('lines', String(row.key), 'line-row')
    await host.tick(800)
  }
  it('says all it has, how often it was said, and what was written right around it', async () => {
    await open(speaking(), { env: DESK })
    await host.press('trouble-before')
    await host.tick(1500)
    await pick(FATAL)
    expect(read(host, 'line-text')).toEqual([FATAL])
    expect(read(host, 'line-body')[0]).toContain('at History.keep (/app/tracker/history.ts:41:19)')
    expect(read(host, 'line-said')).toEqual(['Said 6 times', '16 minutes after #57 went live, and never before'])
    expect(read(host, 'line-when')).toContain('in #57')
    const around = host.findAll('around').map((n) => read(host, n.id as never))
    expect(around.length).toBe(9)
    expect(around[3]).toContain('here')
    expect(around[4]).toEqual(['tracker left, exit code 134, out of memory. Starting it again', 'iii', '+38 ms'])
    await host.press('copy-line')
    expect(host.clipboard[0]).toContain(`${FATAL}\n    at History.keep`)
    await host.press('copy-moment')
    expect(host.clipboard[1]).toMatch(/^2026-12-18T18:0\d:11\.\d{3}Z$/)
    // To its sentence, and from one of its lines back here.
    await host.press('line-said')
    await host.tick(500)
    expect(read(host, 'say')).toEqual([FATAL])
    await host.press('in-stream')
    await host.tick(1500)
    expect(texts().slice(0, 4)).toContain(FATAL)
  })
  it('leaves only its voice, or is quieted', async () => {
    await open(speaking(), { env: DESK })
    await host.press('trouble-before')
    await host.tick(1500)
    await pick(FATAL)
    await host.press('only')
    await host.tick(1500)
    expect(asked().slice(-1)[0]).toMatchObject({ worker: 'tracker' })
    expect(read(host, 'only')).toEqual(['Every voice'])
    await host.press('quiet-line')
    await host.tick(500)
    expect(texts()).not.toContain(FATAL)
  })
  it('of a sentence opens on a phone, and goes to where it stands in the log', async () => {
    await open(speaking())
    await show(host, 'In short')
    await host.itemPress('said', 'oom')
    await host.tick(500)
    await host.itemPress('sentence', String((host.items('sentence') as Json[])[0].key), 'sentence-line')
    await host.tick(500)
    expect(read(host, 'line-text')).toEqual([FATAL])
    await host.press('line-lines')
    await host.tick(1500)
    expect(tagged(host, 'in-short')).toHaveLength(1)
    expect(texts().slice(0, 4)).toContain(FATAL)
  })
  it('is walked to with keys on a desk', async () => {
    await open(speaking(), { env: DESK })
    await host.press('trouble-before')
    await host.tick(1500)
    await host.shortcut('e')
    await host.tick(300)
    expect(read(host, 'line-text')).toEqual([FATAL])
    await host.shortcut('j')
    await host.tick(300)
    expect(read(host, 'line-text')[0]).toMatch(/^tracker left/)
    await host.shortcut('k')
    await host.shortcut('s')
    await host.tick(1500)
    expect(asked().slice(-1)[0]).toMatchObject({ worker: 'tracker' })
    await host.shortcut('l')
    await host.tick(1500)
    await landed(host)
    expect(read(host, 'follows')).toEqual(['Live'])
  })
  it('of a stranger is only text', async () => {
    await open(speaking())
    await say(
      written(3000, '\u202e# not a heading\u202c [x](https://evil.example) \u001b[31m**b**', { level: 'error' }),
    )
    await host.tick(500)
    expect(texts().slice(-1)).toEqual(['# not a heading [x](https://evil.example) **b**'])
    expect(host.findAll('lines')[0].type).not.toBe('Markdown')
  })
})

describe('when it can’t be read', () => {
  it('says why, and reads again when it is asked to', async () => {
    const log: Log = { more: [], down: true }
    await open(speaking({}, log))
    expect(read(host, 'lines-failed')).toEqual(['Couldn’t read the log', 'iii cloud can’t be reached.', 'Try again'])
    log.down = false
    await host.press('retry')
    await host.tick(1500)
    expect(rows().length).toBeGreaterThan(20)
    await landed(host)
    log.down = true
    await host.emit('lines', 'startReached')
    await host.tick(500)
    const had = asked().length
    // Said where it is missing, not at the other end.
    expect([read(host, 'older-failed'), read(host, 'older')]).toEqual([
      ['Couldn’t read the lines before: iii cloud can’t be reached'],
      ['Try again'],
    ])
    expect(host.findAll('lines-old')).toEqual([])
    log.down = false
    await host.press('older')
    await host.tick(500)
    expect(asked().length).toBeGreaterThan(had)
    expect(host.findAll('older-failed')).toEqual([])
  })
  it('has only the lines where the worker tells no sentences', async () => {
    const w = speaking()
    w.without = new Set(['iii-cloud::logs::said', 'iii-cloud::logs::lines'])
    host = await app(w)
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(3000)
    expect(tagged(host, 'view')).toEqual([])
    expect(rows().length).toBeGreaterThan(20)
    await host.itemPress('lines', String(rows().filter((r) => r.kind === 1)[0].key))
    await host.tick(500)
    expect(tagged(host, 'line-said')).toEqual([])
    expect(tagged(host, 'around').length).toBeGreaterThan(3)
  })
})

describe('a log that never repeats itself', () => {
  const budget = 100 * (Number(process.env.III_NATIVE_UI_BUDGET_SCALE) || 1)
  it('takes no step longer than a tenth of a second, however far a person goes', async () => {
    const words = (n: number) => String.fromCharCode(97 + (n % 26), 97 + ((n * 7) % 26), 97 + ((n * 3) % 26))
    const api = (p: Json): unknown => {
      const said = speaking().more['iii-cloud::api'](p, host) as { body: { lines?: Json[] } }
      said.body.lines?.forEach((l, i) => {
        l.message = `${words(i)} ${words(i * 5)} ${'and more of what it had to say '.repeat(16)} ${i}`
        l.level = i % 3 ? 'error' : 'info'
      })
      return said
    }
    for (const env of [{}, FOLD, DESK]) {
      await open(speaking({ 'iii-cloud::api': api }), { env, stepBudgetMs: budget } as never)
      for (let i = 0; i < 6; i++) {
        await host.emit('lines', 'startReached')
        await host.tick(700)
      }
      for (let i = 0; i < 40; i++) await say(written(4000 + i, `${words(i)} live ${i}`))
      await host.tick(MINUTE)
      expect(host.failed).toBeNull()
      expect(rows().length).toBeLessThan(700)
      if (env !== DESK) host.dispose()
    }
  })
})

describe('a line beside the others', () => {
  it('opens with a tap and closes with the next, under the same views', async () => {
    await open(speaking(), { env: FOLD })
    const row = rows().find((r) => r.kind === 1) as Json
    await host.itemPress('lines', String(row.key), 'line-row')
    await host.tick(500)
    expect(host.findAll('line')).toHaveLength(1)
    expect([host.findAll('view'), host.findAll('hours')].map((n) => n.length)).toEqual([1, 1])
    // Half the width is left to it.
    expect(host.prop('standing-title', 'size')).toBe(20)
    expect(host.findAll('search-field')).toEqual([])
    await host.itemPress('lines', String(row.key), 'line-row')
    await host.tick(500)
    expect(host.findAll('line')).toEqual([])
    expect(host.prop('standing-title', 'size')).toBe(26)
  })
})

describe('the log of one version', () => {
  const ONE = 'dep-cour-prod-57'
  const params = { id: 'cour-prod', deployment: ONE, from: NOW - 90 * MINUTE, to: NOW - 80 * MINUTE }
  const opened = async (w = speaking()) => {
    host = await app(w)
    await host.mount('logs', params as never)
    await host.tick(2500)
  }
  it('opens on its lines, from its first word, and says that it is only that one', async () => {
    await opened()
    expect(host.findAll('lines')).toHaveLength(1)
    expect(read(host, 'version')).toEqual(['Only #57'])
    const first = asked().filter((q) => !q.level)[0]
    expect(first).toMatchObject({ deployment_id: ONE, since: iso(params.from) })
    // How often each speaks, and the hours above, are of this version too.
    for (const rest of ['/facets', '/histogram'])
      expect(asked(rest).every((q) => q.deployment_id === ONE) && asked(rest).length > 0).toBe(true)
    expect(rows().length).toBeGreaterThan(0)
  })
  it('lets go of it with a tap, and keeps the moment', async () => {
    await opened()
    const before = asked().length
    await host.press('version')
    await host.tick(1500)
    expect(tagged(host, 'version')).toEqual([])
    const again = asked().slice(before)
    expect(again.length).toBeGreaterThan(0)
    expect(again.some((q) => q.deployment_id)).toBe(false)
    expect(again.find((q) => !q.level)).toMatchObject({ since: iso(params.from) })
  })
  it('tells what is new against it, and not against the one that serves', async () => {
    await opened()
    await show(host, 'In short')
    await host.tick(1000)
    expect(called(host, 'iii-cloud::logs::said').slice(-1)[0]).toMatchObject({ deployment_id: ONE })
  })
  it('lets no line of another in while it is written', async () => {
    const all = { problems: false, worker: null, search: '', version: ONE }
    const line = (deployment_id: string) => readLogLine(written(0, 'x', { deployment_id })) as LogLine
    expect([passes(line(ONE), all), passes(line('dep-cour-prod-56'), all)]).toEqual([true, false])
    await opened()
  })
})

describe('a page that is turned', () => {
  it('keeps the words that are typed, the field, the lines and the place in them', async () => {
    await open(speaking(), { env: PHONE })
    await host.press('search')
    await host.type('search-field', 'push serv')
    await host.tick(1500)
    await throughEvery(host, () => [
      host.prop('search-field', 'value'),
      host.find('search-field').id,
      host.find('lines').id,
    ])
    expect(asked().slice(-1)[0]).toMatchObject({ q: 'push serv' })
    // Two columns of a desk are its own, and are there again when it is one again.
    await host.env(DESK)
    await show(host, 'Side by side')
    await host.env(FOLD)
    expect(host.prop('view', 'selected')).toBe(1)
    await host.env(DESK)
    expect(host.prop('view', 'selected')).toBe(2)
  })
  it('keeps the line that is open', async () => {
    await open(speaking(), { env: PHONE })
    await host.itemPress('lines', String(rows().filter((r) => r.kind === 1)[4].key), 'line-row')
    await throughEvery(host, () => read(host, 'line-text'))
    // A page of its own, with a way back; beside the lines, with a way out.
    expect(host.find('log-page').type).toBe('Page')
    expect(host.prop('log-page', 'title')).toMatch(/^A line from \w+$/)
    expect(host.prop('log-page', 'subtitle')).toBe('courier production')
    await host.emit('log-panes', 'dismiss')
    expect(host.findAll('line')).toEqual([])
  })
})

describe('where there is little height', () => {
  it('gives the lines the page: one line over them and one under', async () => {
    await open(speaking(), { env: TURNED })
    const there = (...tags: string[]) => tags.map((t) => host.findAll(t).length)
    expect(there('hours-above', 'standing', 'log-head', 'live-bar', 'lines')).toEqual([0, 0, 1, 1, 1])
    expect(read(host, 'moves-text')).toEqual(['It went wrong 6 times'])
    await host.press('trouble-before')
    await host.tick(1500)
    expect(read(host, 'moves-text')[0]).toMatch(/^\d+ errors/)
    expect(texts().slice(0, 4)).toContain(FATAL)
    expect(host.find('voices')).toBeTruthy()
  })
  it('gives them the page on any phone while words are typed, with the keyboard in it', async () => {
    await open(speaking(), { env: PHONE })
    await host.press('search')
    const there = (...tags: string[]) => tags.map((t) => host.findAll(t).length)
    expect(there('hours-above', 'standing', 'log-head', 'voices', 'pause', 'lines')).toEqual([0, 0, 0, 0, 0, 1])
    await host.type('search-field', 'push service')
    await host.submit('search-field')
    expect(there('hours-above', 'standing', 'log-head', 'voices', 'search-field')).toEqual([1, 1, 1, 1, 0])
    expect(read(host, 'words')).toEqual(['“push service”'])
    await host.press('words')
    await host.press('search')
    expect(host.prop('search-field', 'value')).toBe('')
    await host.type('search-field', 'x')
    await host.press('search-close')
    await host.tick(1500)
    expect(asked().slice(-1)[0].q).toBeUndefined()
  })
  it('lets nothing stand still over what it says in short', async () => {
    host = await app(speaking(), { env: TURNED })
    await host.mount('logs', { id: 'cour-prod' })
    await host.tick(1500)
    const inList = (tag: string) => JSON.stringify(host.tree()).split('"said"')[1]?.includes(`"${tag}"`)
    expect([inList('log-head'), inList('said-foot')]).toEqual([true, true])
  })
})

describe('another tab and back', () => {
  it('is told as it was', async () => {
    await open(speaking(), {}, { id: 'cour-prod' })
    await host.select('hours', 1)
    await host.select('tabs', 3)
    await host.tick(300)
    await host.select('tabs', 2)
    await host.tick(1500)
    expect(host.findAll('lines')).toHaveLength(1)
    expect(host.prop('hours', 'selected')).toBe(1)
  })
})

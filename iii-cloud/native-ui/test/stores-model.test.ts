import { describe, expect, it } from 'vitest'
import type { Bars } from '../src/model/api'
import {
  changedText,
  changeText,
  findingOf,
  heldText,
  holds,
  linkOf,
  peakOf,
  readCopies,
  readExport,
  readStores,
  restTitle,
  type Store,
  squaresOf,
  stateText,
  storeName,
  underIt,
  worstOf,
} from '../src/model/stores'
import { DAY, HOUR, MINUTE } from '../src/model/words'
import { bucket, kept, postgres, queue, store } from './machines'

const T = Date.parse('2026-12-03T20:00:00Z')
const NOW = '2026-12-03T19:58:00Z'
const read = (resources: unknown[], env = 'cour-prod') => readStores({ resources }, env) as Store[]
const title = (...raw: unknown[]) => {
  const all = read(raw)
  return worstOf(all.map((s) => findingOf(s, all, null, T)))?.title ?? restTitle(all, T)
}
/** A day by the quarter of an hour: `now` an hour at the end, `then` an hour, `ago` hours after this one yesterday. */
const day = (now: number, then: number, ago = 3): Bars => {
  const requests = Array.from({ length: 96 }, () => now / 4)
  for (let i = 0; i < 4; i++) requests[ago * 4 + i] = then / 4
  requests[95] = 1
  return { from: T - DAY, every: 15 * MINUTE, requests, errors: [], timed: null, quick: null, asOf: T }
}

describe('what wasn’t read of what is kept', () => {
  const none = (raw: unknown, more: object = {}) => ({ ...(raw as object), reading: null, ...more })
  const unread = (raw: unknown, ...names: string[]) => {
    const reading = { ...((raw as { reading: object }).reading as Record<string, unknown>) }
    for (const n of names) reading[n] = null
    return { ...(raw as object), reading }
  }
  const second = { ...(postgres(NOW, 3, 20) as object), id: 'store-reports', alias: 'reports' }
  it('is named beside what has room', () => {
    expect(title(postgres(NOW, 3, 20), queue(NOW, 0, 0))).toBe('Nothing is close to full')
    expect(title(postgres(NOW, 3, 20), none(queue(NOW, 0, 0)))).toBe(
      'Queue wasn’t read yet, nothing else is close to full',
    )
    expect(title(queue(NOW, 2, 1), none(second), none(postgres(NOW, 1, 20)))).toMatch(
      /^Postgres reports and Postgres \w+ weren’t read yet, nothing else is close to full$/,
    )
    // How many files there are says nothing of a limit.
    expect(title(postgres(NOW, 3, 20), none(bucket(NOW, 3)))).toBe('Nothing is close to full')
    // Somebody else’s machine is never read, and one that isn’t made yet has nothing to read.
    expect(title(postgres(NOW, 3, 20), none(queue(NOW, 0, 0), { status: 'provisioning' }))).toBe(
      'Nothing is close to full',
    )
    expect(title(none(postgres(NOW, 3, 20)))).toBe('It keeps Postgres')
  })
  it('is no zero', () => {
    const [q] = read([unread(queue(NOW, 128, 0), 'messages_unacknowledged')])
    expect(findingOf(q, [q], null, T)).toMatchObject({
      title: '128 messages wait',
      detail: 'Whether anybody takes them wasn’t read.',
      tone: 'warning',
    })
    const [few] = read([unread(queue(NOW, 3, 0), 'messages_unacknowledged')])
    expect(findingOf(few, [few], null, T)).toBe(null)
    const [taken] = read([queue(NOW, 3, 0)])
    expect(findingOf(taken, [taken], null, T)?.title).toBe('3 messages wait, and nobody takes them')
    const [never] = read([unread(queue(NOW, 3, 0), 'messages_ready')])
    expect([holds(never), underIt(never), heldText(never)]).toEqual(['not read yet', '', 'It wasn’t read yet'])
    const [empty] = read([queue(NOW, 0, 0)])
    expect([holds(empty), underIt(empty), heldText(empty)]).toEqual(['Empty', 'nothing waits', 'Nothing waits in it'])
    const [disk] = read([unread(postgres(NOW, 3, 20), 'bytes')])
    expect(holds(disk)).toBe('not read yet')
  })
})

describe('what an environment keeps', () => {
  it('is one database, with a password for each name it goes by', () => {
    const second = {
      ...(postgres(NOW, 9, 20) as object),
      alias: 'primary',
      used_by: ['notify'],
      bindings: [
        { environment_id: 'cour-prod', alias: 'main', credential_id: 'login-main' },
        { environment_id: 'cour-prod', alias: 'primary', credential_id: 'login-2' },
        { environment_id: 'supp-stg', alias: 'theirs', credential_id: 'login-2' },
      ],
      rotation: { id: 'r', state: 'delivered', overlap_until: '2026-12-03T20:10:00Z' },
    }
    const [one, ...more] = read([postgres(NOW, 9, 20), second])
    expect(more).toEqual([])
    expect([one.alias, one.usedBy]).toEqual(['primary', ['api', 'database', 'notify']])
    expect(one.logins.map((l) => [l.alias, l.id, l.shared, l.turn, l.until])).toEqual([
      ['main', 'login-main', [], null, null],
      ['primary', 'login-2', ['supp-stg'], 'starting', T + 10 * MINUTE],
    ])
  })
  it('has no password to change where it is somebody else’s, or where nothing here comes in', () => {
    const theirs = store('old', 'database', ['api'], {
      mode: 'external',
      credentials: null,
      connection: [
        { name: 'OLD_URL', status: 'missing' },
        { name: 'OLD_CA', status: 'missing', required: false },
      ],
    })
    const [a, b] = read([theirs, store('main', 'database', [], { bindings: [] })])
    expect([a.logins, a.missing, b.logins]).toEqual([[], ['OLD_URL'], []])
  })
  it('knows a change of any kind of store, and survives what it doesn’t know', () => {
    const [redis] = read([store('default', 'state', [], { credentials: { rotated_at: null, rotating: true } })])
    expect(redis.logins[0]).toMatchObject({ id: null, turn: 'given', changed: null })
    expect(read([{ id: 'x', kind: 'graph' }, null, { kind: 'queue' }])).toEqual([])
    expect(readStores(null, 'x')).toBe(null)
  })
  it('calls each by its kind, and by its name where there are two', () => {
    const all = read([postgres(NOW, 1, 20), store('other', 'database', []), bucket(NOW, 3)])
    expect(all.map((s) => storeName(s, all))).toEqual(['Postgres main', 'Postgres other', 'Files'])
  })
})

describe('the biggest line', () => {
  it('says the worst of them all', () => {
    expect(title(...kept(NOW))).toBe('Nothing is close to full')
    expect(title(postgres(NOW, 17, 20), queue(NOW, 128, 0))).toBe('128 messages wait, and nobody takes them')
    expect(title(queue(NOW, 128, 4), postgres(NOW, 20, 20))).toBe('Postgres has no session left')
    expect(title(postgres(NOW, 16, 20))).toBe('Postgres is nearly out of sessions')
    expect(title(postgres(NOW, 15, 20))).toBe('Nothing is close to full')
    expect(title(postgres(NOW, 5, 20, { read_only_since: NOW }))).toBe('Postgres takes nothing more')
    expect(title(postgres(NOW, 5, 20, { status: 'failed' }))).toBe('Postgres couldn’t be made')
    expect(title(queue(NOW, 1, 0))).toBe('1 message waits, and nobody takes them')
    expect(title(queue(NOW, 99, 3))).toBe('Nothing is close to full')
    expect(title(queue(NOW, 1200, 3))).toBe('1,200 messages wait')
    expect(title(postgres(NOW, 5, 20, { rotation: { state: 'stalled' } }))).toBe(
      'The new password didn’t reach everybody',
    )
    expect(title(postgres(NOW, 5, 20, { rotation: { state: 'delivering' } }))).toBe('Postgres gets a new password')
  })
  it('says no room where none is known, nor what an old reading said as if it were now', () => {
    expect(title(kept(NOW)[1], bucket(NOW, 40))).toBe('It keeps Redis and files')
    expect(title(postgres('2026-12-03T17:00:00Z', 5, 20))).toBe('Nothing was close to full 3 hours ago')
    expect(title(postgres(NOW, 5, 20, { reading: null }))).toBe('It keeps Postgres')
  })
  it('never says what is paid', () => {
    const said = JSON.stringify([
      findingOf(read([postgres(NOW, 5, 20, { read_only_since: NOW })])[0], [], null, T),
      stateText(read([store('x', 'state', [], { status: 'unused' })])[0]),
    ])
    expect(said).not.toMatch(/plan|bill|paid|pay|price|upgrade/i)
    expect(said).toContain('Ask an owner of the team.')
  })
})

describe('the sessions of the next hours', () => {
  const of = (open: number, limit = 60) => read([postgres(NOW, open, limit)])[0]
  it('grow as the requests did the day before', () => {
    const peak = peakOf(of(34), day(1000, 1560), T)
    expect(peak).toEqual({ open: 53, limit: 60, at: T + 3.5 * HOUR })
    expect(findingOf(of(34), [], peak, T)).toMatchObject({
      tone: 'warning',
      title: 'Close to full in 4 hours',
      detail: 'Postgres: 34 of 60 are open, about 53 then, if they grow as the requests did the day before.',
    })
    // Far from its limit then too: nothing to say.
    expect(peakOf(of(20), day(1000, 1560), T)).toBe(null)
  })
  it('are never said to be more than it takes', () => {
    expect(peakOf(of(34), day(1000, 2900), T)?.open).toBe(60)
  })
  it('aren’t guessed from too little, from a day of another size, from an old reading, nor from later than twelve hours', () => {
    expect(peakOf(of(4), day(1000, 1560), T)).toBe(null)
    expect(peakOf(of(34), day(40, 60), T)).toBe(null)
    expect(peakOf(of(34), day(1000, 4000), T)).toBe(null)
    expect(peakOf(of(34), day(1000, 800), T)).toBe(null)
    expect(peakOf(of(34), day(1000, 1560, 14), T)).toBe(null)
    expect(peakOf(of(34), null, T)).toBe(null)
    expect(peakOf({ ...of(34), read: { ...(of(34).read as object), at: T - HOUR } } as Store, day(1000, 1560), T)).toBe(
      null,
    )
  })
})

describe('the squares', () => {
  it('are one a session, and stand for more where there are many', () => {
    expect(squaresOf({ open: 34, limit: 60 }, { open: 53, limit: 60, at: T })).toEqual({
      each: 1,
      open: 34,
      soon: 19,
      free: 7,
    })
    expect(squaresOf({ open: 9, limit: 20 }, null)).toEqual({ each: 1, open: 9, soon: 0, free: 11 })
    expect(squaresOf({ open: 301, limit: 500 }, null)).toEqual({ each: 5, open: 61, soon: 0, free: 39 })
    expect(squaresOf({ open: 25, limit: 20 }, null)).toEqual({ each: 1, open: 20, soon: 0, free: 0 })
  })
})

describe('a new password', () => {
  const login = read([postgres(NOW, 5, 20)])[0].logins[0]
  it('says who starts again, here and elsewhere, and how long the old one works', () => {
    expect(changeText(login, true, ['support staging'])).toBe(
      'api and database start again with the new one, on the version that serves now. support staging uses it too, and starts again. The old one works for 10 more minutes at least, and until everybody has the new one.',
    )
    expect(changeText(login, false, [])).toMatch(/^It is stopped: api and database get the new one when it starts\./)
    expect(changeText({ ...login, usedBy: [] }, true, [])).toMatch(/^Nobody uses it here\./)
  })
  it('says how old the one of now is', () => {
    expect(changedText(login, T)).toBe('changed 67 days ago')
    expect(changedText({ ...login, changed: T - HOUR }, T)).toBe('changed today')
    expect(changedText({ ...login, changed: null }, T)).toBe('never changed')
  })
})

describe('a night without a copy', () => {
  const copies = (...ago: number[]) => ({ on: true, all: ago.map((h) => ({ id: `${h}`, at: T - h * HOUR, bytes: 1 })) })
  const [main] = read([postgres(NOW, 5, 20)])
  const say = (s: Store, c: ReturnType<typeof copies>, all: readonly Store[] = [s]) =>
    findingOf(s, all, null, T, c)?.title ?? null
  it('is said with the age of the newest, once a night went by', () => {
    expect(say(main, copies(35, 59))).toBe(null)
    expect(say(main, copies(37.5, 59))).toBe('The last copy is 37 hours old')
    expect(say(main, copies(15 * 24 + 5))).toBe('The last copy is 15 days old')
  })
  it('names the database where there are two', () => {
    const two = [main, { ...main, id: 'other', alias: 'reports' }]
    expect(say(two[1], copies(72), two)).toBe('The last copy of Postgres reports is 3 days old')
  })
  it('is said of one that has none at all, but for a new one', () => {
    expect(say({ ...main, made: T - 40 * DAY }, copies())).toBe('Postgres has no copy')
    expect(say({ ...main, made: T - 5 * HOUR }, copies())).toBe(null)
    // When it was made isn't known: nothing is said that may not be so.
    expect(say({ ...main, made: null }, copies())).toBe(null)
  })
  it('is said of nothing iii cloud doesn’t copy', () => {
    expect(say(main, { ...copies(400), on: false })).toBe(null)
    expect(say(read([bucket(NOW, 10)])[0], copies(400))).toBe(null)
  })
  it('comes before what only may be, wherever that is, and after what stopped', () => {
    const peak = { open: 19, limit: 20, at: T + HOUR }
    const near = findingOf(read([postgres(NOW, 18, 20)])[0], [main], peak, T)
    const late = findingOf(main, [main], peak, T, copies(72))
    expect(late?.title).toBe('The last copy is 3 days old')
    expect(worstOf([near, late])).toBe(late)
    const full = findingOf(read([postgres(NOW, 20, 20)])[0], [main], null, T)
    expect(worstOf([late, full])).toBe(full)
  })
})

describe('copies and exports', () => {
  it('says whether any copy is made, and has the newest first', () => {
    expect(readCopies({ enabled: false, backups: [], message: 'x' })).toEqual({ on: false, all: [] })
    const one = (id: string, created_at: string) => ({ id, created_at, bytes: 5, sha256: 'x' })
    const all = readCopies({
      enabled: true,
      backups: [one('a', '2026-12-01T03:00:00Z'), one('b', '2026-12-02T03:00:00Z'), { id: 'c' }],
    })
    expect(all?.all.map((c) => c.id)).toEqual(['b', 'a'])
    expect(readCopies({})).toBe(null)
    // It makes them, and the list isn't there: not the same as none.
    expect(readCopies({ enabled: true })).toBe(null)
    expect(readCopies({ enabled: true, backups: null })).toBe(null)
    expect(readCopies({ enabled: true, backups: [] })).toEqual({ on: true, all: [] })
  })
  it('knows an export until its hour is over', () => {
    const raw = {
      id: 'e',
      state: 'ready',
      expires_at: '2026-12-03T20:30:00Z',
      requested_at: NOW,
      requested_by: 'Leo',
      bytes: 9,
    }
    expect(readExport(raw, T)).toMatchObject({ state: 'ready', by: 'Leo', bytes: 9, reason: null })
    expect(readExport(raw, T + HOUR)?.state).toBe('expired')
    expect(readExport({ ...raw, requested_by: 'leo@acme.example' }, T)?.by).toBe(null)
    expect(readExport({ ...raw, state: 'failed', reason: { code: 'too_slow', message: 'x' } }, T)?.reason).toBe(
      'It took over 30 minutes, three times',
    )
    expect(readExport({ ...raw, state: 'failed', reason: { code: 'lost', message: 'x' } }, T)?.reason).toBe(
      'iii cloud couldn’t write it',
    )
    expect(readExport(null, T)).toBe(null)
  })
  it('opens nothing but a safe link', () => {
    expect(linkOf({ url: 'https://files.example/x?sign=1' })).toBe('https://files.example/x?sign=1')
    for (const url of ['http://files.example/x', 'javascript:x', 'https://a b', 7]) expect(linkOf({ url })).toBe(null)
    expect(linkOf('PK...')).toBe(null)
  })
})

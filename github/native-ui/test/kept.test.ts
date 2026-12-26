/** What is there before GitHub answers: the last list, off this device, and a page out of its card. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { app, drafts, itemOf, type Json, MINUTE, NOW, read, shown, WIDE, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const PENDING = 'github::pending'
const ITEM = 'github::item'
const copy = (v: unknown) => JSON.parse(JSON.stringify(v))

/** Answers `fn` only once `give` is called. */
function slowly(w: World, fn: string) {
  let give = () => {}
  const until = new Promise<void>((go) => {
    give = go
  })
  const answer = async (payload: unknown) => {
    const p = payload as Json
    await until
    if (w.broken[fn]) throw w.broken[fn]
    const { fresh: _, ...rest } = p
    const key = JSON.stringify(Object.fromEntries(Object.entries(rest).sort()))
    return copy(w.day[`${fn} ${key}`])
  }
  return { calls: { [fn]: answer } as Json, give }
}
/** What the device has after the app was open over `w`. */
async function before(w: World = world(), options: Json = {}): Promise<Json> {
  host = await app(w, options)
  await host.mount('root')
  await host.settle()
  await host.tick(1000)
  const storage = Object.fromEntries(host.storage)
  host.dispose()
  return storage
}
/** Opens the app some time later, with a reading that waits for `give`. */
async function again(storage: Json, w: World = world(), page = 'root', options: Json = {}) {
  const slow = slowly(w, PENDING)
  host = await app(w, { storage, now: NOW + 2 * MINUTE, ...options, calls: { ...slow.calls, ...options.calls } })
  await host.mount(page, options.params ?? {})
  await host.tick(1)
  return async () => {
    slow.give()
    await host.settle()
  }
}
const keys = (tag = 'repos') => (host.items(tag) as Json[]).map((r) => r.key)
const bea = { login: 'bea', name: 'Bea', bot: false }

describe('the last list', () => {
  it('is there at once, says from when it is, and gives way to what is read', async () => {
    const w = world()
    const give = await again(await before(), w)
    expect(host.prop('hero', 'text')).toBe('7 wait for you')
    expect(host.prop('hero-under', 'text')).toBe('from 2 min ago, updating')
    expect(keys()).toContain('acme/shop#482')
    expect(shown(host, 'loading')).toBe(false)
    await give()
    expect(host.prop('hero-under', 'text')).toBe('in 3 repositories')
  })

  it('says the same over a wide page', async () => {
    const give = await again(await before(), world(), 'root', WIDE)
    expect(read(host).slice(0, 2)).toEqual(['7 wait for you', 'from 2 min ago, updating'])
    expect(host.prop('new-issue', 'enabled')).toBe(false)
    await give()
    expect(read(host).slice(0, 2)).toEqual(['7 wait for you', 'in 3 repositories'])
  })

  it('decides nothing: what writes waits for a reading', async () => {
    const give = await again(await before())
    await host.tick(1000)
    expect(host.prop('run-again', 'enabled')).toBe(false)
    await host.itemPress('repos', 'acme/billing#212')
    await host.tick(1000)
    expect(host.prop('peek-do', 'enabled')).toBe(false)
    await host.emit('peek', 'dismiss')
    await host.itemPress('repos', 'acme/mailer#96')
    await host.type('peek-answer', 'Yes.')
    await host.tick(1000)
    expect(host.prop('peek-do', 'enabled')).toBe(false)
    await give()
    await host.tick(1000)
    expect(host.prop('peek-do', 'enabled')).toBe(true)
    expect(host.prop('run-again', 'enabled')).toBe(true)
    expect(host.requests.filter((r) => r.method === 'call' && /review|reply|rerun/.test(String(r.args.fn)))).toEqual([])
  })

  it('one at a time takes the one that is read when the one in front is there no more', async () => {
    const w = world()
    const storage = await before()
    const p = w.day[`${PENDING} {}`]
    for (const r of p.repos) r.items = r.items.filter((c: Json) => c.number !== 482)
    p.order = p.order.filter((r: Json) => r.number !== 482)
    const give = await again(storage, w, 'next')
    expect(shown(host, 'now-482')).toBe(true)
    await give()
    expect(shown(host, 'now-482')).toBe(false)
    expect(shown(host, 'gone')).toBe(false)
  })

  it.each([
    ['one at a time', 'next', {}, 'now-482'],
    ['beside the list', 'root', WIDE, 'title'],
  ])('one that was read too is no longer only its word, %s', async (_, page, options, tag) => {
    const w = world()
    const title = 'Retry warehouse-api with backoff'
    const give = await again(await before(), w, page, options)
    await give()
    expect(read(host, tag)).toContain(title)
    // It waits no more: the person is at it all the same.
    const p = w.day[`${PENDING} {}`]
    for (const r of p.repos) r.items = r.items.filter((c: Json) => c.number !== 482)
    p.order = p.order.filter((r: Json) => r.number !== 482)
    await host.tick(3 * MINUTE)
    await host.settle()
    expect(read(host)).toContain('6 wait for you')
    expect(read(host, tag)).toContain(title)
  })

  it('goes with whoever it was for, when somebody else is signed in', async () => {
    const w = world()
    const p = w.day[`${PENDING} {}`]
    p.viewer = bea
    for (const r of p.repos) r.items = []
    p.order = []
    const give = await again(await before(), w)
    expect(keys()).toContain('acme/shop#482')
    await give()
    expect(keys().filter((k) => k.includes('#'))).toEqual([])
    expect(host.storage.has('waits')).toBe(false)
    await host.tick(1000)
    expect((host.storage.get('waits') as Json).who).toBe('github.com/bea')
    expect(JSON.stringify(host.storage.get('waits'))).not.toContain('Retry warehouse-api')
  })

  it('goes when nobody is signed in, and does not come back', async () => {
    const w = world({ broken: { [PENDING]: new HostError('not_signed_in', 'gh auth login') } })
    const give = await again(await before(), w)
    expect(keys()).toContain('acme/shop#482')
    await give()
    expect(read(host, 'error')[0]).toBe('GitHub is not signed in here')
    expect(host.storage.has('waits')).toBe(false)
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    await again(storage)
    expect(shown(host, 'loading')).toBe(true)
  })

  it.each([
    'timeout',
    'gh_not_found',
    'offline',
    'HANDLER_ERROR',
  ])('goes when the first reading fails: %s', async (code) => {
    const w = world({ broken: { [PENDING]: new HostError(code, 'no answer') } })
    const give = await again(await before(), w)
    expect(keys()).toContain('acme/shop#482')
    await give()
    // Nobody said whose it is.
    expect(host.findAll('repos')).toEqual([])
    expect(read(host).join(' ')).not.toContain('Retry warehouse-api')
    expect(read(host, 'error').length).toBeGreaterThan(0)
  })

  it('is only for the repositories it was read for', async () => {
    const storage = await before()
    await again({ ...storage, settings: { repos: ['acme/docs'], quiet: false, folded: [] } })
    expect(shown(host, 'loading')).toBe(true)
  })

  it('nothing in it is nothing at the last look, not nothing', async () => {
    const w = world()
    for (const r of w.day[`${PENDING} {}`].repos) r.items = []
    w.day[`${PENDING} {}`].order = []
    const give = await again(await before(w), w)
    expect(host.prop('hero', 'text')).toBe('Nothing waited at the last look')
    await give()
    expect(host.prop('hero', 'text')).toBe('Nothing waits for you')
  })

  it('fits in what a value of the storage may have, with the first rows', async () => {
    const w = world()
    const [shop] = w.day[`${PENDING} {}`].repos
    for (let n = 1000; n < 1060; n++)
      shop.items.push({ ...copy(shop.items[0]), number: n, title: 'Ação '.repeat(40), excerpt: 'é'.repeat(900) })
    const { waits } = await before(w)
    expect(Buffer.byteLength(JSON.stringify(waits))).toBeLessThan(64 * 1024)
    expect(waits.answer.repos[0].items[0].number).toBe(482)
    expect(waits.answer.repos[0].items.length).toBeGreaterThan(20)
    await again({ waits })
    expect(keys()).toContain('acme/shop#482')
  })

  it('that is broken is passed over', async () => {
    await again({ waits: { who: 3, about: null, answer: 'no' } })
    expect(shown(host, 'loading')).toBe(true)
  })
})

describe('a page out of its card', () => {
  const EARLY = [
    'Address form keeps what was typed',
    'Ana',
    '+184',
    '−37',
    'Yours. It is a draft. 2 of 18 checks still run.',
    'Pipeline',
    '16 of 18 passed, 2 running',
    'Reading the rest',
  ]
  const day = () => {
    const w = drafts()
    const { pr } = itemOf(w, 491).card
    Object.assign(pr, { additions: 184, deletions: 37 })
    return w
  }
  it('has its title, who, how it stands and its checks, and no answer to give yet', async () => {
    const w = day()
    const slow = slowly(w, ITEM)
    host = await app(w, { calls: slow.calls })
    await host.mount('root')
    await host.settle()
    await host.mount('item', { repo: 'acme/shop', number: 491 })
    await host.tick(1)
    expect(read(host, 'early')).toEqual(EARLY)
    expect([shown(host, 'ready'), shown(host, 'loading')]).toEqual([false, false])
    slow.give()
    await host.settle()
    expect(shown(host, 'early')).toBe(false)
    expect(shown(host, 'ready')).toBe(true)
  })

  it('says nothing of checks that were not read', async () => {
    const w = day()
    for (const r of w.day[`${PENDING} {}`].repos)
      for (const c of r.items)
        if (c.number === 491) {
          c.pr.unread = ['checks']
          Object.assign(c.pr.checks, { total: 0, passed: 0, running: 0 })
        }
    const slow = slowly(w, ITEM)
    host = await app(w, { calls: slow.calls })
    await host.mount('root')
    await host.settle()
    await host.mount('item', { repo: 'acme/shop', number: 491 })
    await host.tick(1)
    const said = read(host, 'early')
    expect(said).toContain('Yours. It is a draft.')
    expect(said).not.toContain('Pipeline')
    expect(said.join(' ')).not.toMatch(/no checks/i)
  })

  it.each([
    ['somebody else is signed in', (w: World) => (w.day[`${PENDING} {}`].viewer = bea)],
    ['nobody is', (w: World) => (w.broken[PENDING] = new HostError('not_signed_in', 'gh auth login'))],
  ])('goes with the list it is from when %s, though it is still being read', async (_, change) => {
    const w = day()
    const { calls } = slowly(w, ITEM)
    const give = await again(await before(day()), w, 'root', { calls })
    await host.mount('item', { repo: 'acme/shop', number: 491 })
    await host.tick(1)
    expect(read(host, 'early')).toEqual(EARLY)
    change(w)
    const p = w.day[`${PENDING} {}`]
    for (const r of p.repos) r.items = []
    p.order = []
    await give()
    expect(shown(host, 'early')).toBe(false)
    expect(read(host).join(' ')).not.toContain('Address form')
  })

  it('a spinner is never all that the pane beside the list has', async () => {
    const w = day()
    const slow = slowly(w, ITEM)
    host = await app(w, { ...WIDE, calls: slow.calls })
    await host.mount('root')
    await host.settle()
    const pane = () => (host.find('desk').slots?.detail ?? []).map((n: Json) => n.type)
    expect(shown(host, 'early')).toBe(true)
    expect(pane()).not.toContain('Spinner')
    host.dispose()
    // One that no list has.
    const alone = slowly(w, ITEM)
    host = await app(w, { calls: alone.calls })
    await host.mount('item', { repo: 'acme/shop', number: 491 })
    await host.tick(1)
    expect(shown(host, 'loading')).toBe(true)
    alone.give()
    await host.settle()
    expect(read(host, 'title')).toEqual(['Address form keeps what was typed'])
  })
})

/** What changes meanwhile: every change ends on screen, whatever the answers' order, and only it is read again. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { DAY } from '../src/model/time'
import { type Json, memoryOf, NOW, SHOP, SITE, YOU } from './data'
import { answersOf, app, called, elsewhere, find, gate, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function page(name: string, w: World, params: object = {}, options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount(name, params as never)
}
const theirs = (w: World, fn: string, payload: Json) => elsewhere(host, w, fn, payload)
const DOWN = new HostError('invocation_failed', 'sibling_unavailable: it is starting')
/** Holds the answers about one bank back, the next ones of each function named. */
function slow(w: World, bank: string, fns = ['memory::list', 'memory::journal']) {
  const held = gate()
  const left = new Set(fns)
  w.wait = (fn, p) => (p.bank === bank && left.delete(fn) ? held.hold : undefined)
  return held
}

describe('a change is never lost', () => {
  it('another place changes while the first one is read', async () => {
    const w = world()
    await page('find', w)
    const held = slow(w, SHOP)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's5', text: 'Mira owns billing now.' })
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's7' })
    await host.tick(200)
    await theirs(w, 'memory::update', { bank: SITE, id: 't2', text: 'Product photos are cropped by hand.' })
    await host.tick(200)
    held.open()
    await host.tick(1000)
    await host.type('search', 'Mira owns billing')
    expect(shown(host, `row:${SHOP}/s5`)).toBe(true)
    await host.type('search', 'Releases leave on Fridays')
    expect(shown(host, `row:${SHOP}/s7`)).toBe(false)
    await host.type('search', 'cropped by hand')
    expect(shown(host, `row:${SITE}/t2`)).toBe(true)
  })

  it('the page that waited for it is closed before the answer', async () => {
    const w = world()
    host = await app(w)
    await host.mount('find')
    const held = slow(w, SHOP)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's5', text: 'Mira owns billing now.' })
    await host.tick(200)
    await host.unmount(host.deck[0].inst)
    await host.mount('find')
    await theirs(w, 'memory::update', { bank: SITE, id: 't2', text: 'Product photos are cropped by hand.' })
    await host.tick(200)
    held.open()
    await host.tick(1000)
    await host.type('search', 'Mira owns billing')
    expect(shown(host, `row:${SHOP}/s5`)).toBe(true)
    await host.type('search', 'cropped by hand')
    expect(shown(host, `row:${SITE}/t2`)).toBe(true)
  })

  it('forgotten while a reading waits for the days: it is not told again when they come', async () => {
    const w = world()
    await page('week', w)
    await host.mount('memory', { bank: SHOP, id: 's7' })
    const held = slow(w, SHOP, ['memory::journal'])
    await theirs(w, 'memory::update', { bank: SHOP, id: 's5', again: true })
    // What changed is read; the days of its bank are not.
    await host.tick(200)
    w.tells = false
    await host.press('forget')
    expect(read(host, 'meta')).toEqual(['Not told to anybody'])
    held.open()
    await host.tick(400)
    expect(read(host, 'meta')).toEqual(['Not told to anybody'])
    expect(shown(host, 'forget')).toBe(false)
  })

  it('after an outage, what is old is said to be until all of it was read', async () => {
    const w = world()
    await page('find', w)
    w.broken['memory::list'] = DOWN
    await theirs(w, 'memory::update', { bank: SHOP, id: 's5', text: 'Mira owns billing now.' })
    await host.tick(200)
    expect(shown(host, 'notice')).toBe(true)
    delete w.broken['memory::list']
    const held = slow(w, SHOP, ['memory::list'])
    await host.tick(6000)
    await theirs(w, 'memory::update', { bank: SITE, id: 't2', text: 'Product photos are cropped by hand.' })
    await host.tick(200)
    expect(shown(host, 'notice')).toBe(true)
    held.open()
    await host.tick(1000)
    expect(shown(host, 'notice')).toBe(false)
    await host.type('search', 'Mira owns billing')
    expect(shown(host, `row:${SHOP}/s5`)).toBe(true)
  })

  it('what is not told any more follows too', async () => {
    const w = world()
    await page('find', w, { view: 'gone' })
    expect(shown(host, `gone:${SHOP}/s5`)).toBe(false)
    await theirs(w, 'memory::delete', { bank: SHOP, id: 's5' })
    await host.tick(300)
    expect(shown(host, `gone:${SHOP}/s5`)).toBe(true)
    await theirs(w, 'memory::update', { bank: SHOP, id: 's5', again: true })
    await host.tick(300)
    expect(shown(host, `gone:${SHOP}/s5`)).toBe(false)
  })
})

describe('only what changed is read again', () => {
  /** A bank of 1,500 beside the others. */
  const large = (): World => {
    const w = world()
    for (let i = 0; i < 1500; i++) {
      const at = NOW - DAY * 40 - i * 60_000
      const more = { created_at: at, updated_at: at, stated_at: at }
      w.records[SHOP].push(memoryOf(`n${i}`, `Order ${i} was packed by shift ${i % 7} at dock ${i % 11}.`, more))
    }
    return w
  }
  const since = (n: number) =>
    host.requests
      .slice(n)
      .filter((r) => r.method === 'call')
      .map((r) => r.args as { fn: string; payload: Json })

  it('one memory: the one that changed, and nothing of the days where none are shown', async () => {
    const w = large()
    await page('memory', w, { bank: SHOP, id: 's5' })
    await host.tick(500)
    const [before, sent] = [host.requests.length, host.toVm.length]
    await theirs(w, 'memory::update', { bank: SHOP, id: 's5', text: 'Mira owns billing now.' })
    await host.tick(500)
    expect(read(host, 'words')).toEqual(['Mira owns billing now.'])
    expect(since(before).filter((c) => c.fn !== 'memory::transcript')).toMatchObject([
      { fn: 'memory::list', payload: { bank: SHOP, ids: ['s5'] } },
    ])
    const bytes = host.toVm.slice(sent).reduce((n, m) => n + m.length, 0)
    expect(bytes).toBeLessThan(8000)
  })

  it('the week: the days of that place alone', async () => {
    const w = large()
    await page('week', w)
    const before = host.requests.length
    await theirs(w, 'memory::save', { bank: SITE, text: 'The site has a page for each shop now.' })
    await host.tick(500)
    expect(since(before)).toMatchObject([
      { fn: 'memory::journal', payload: { bank: SITE } },
      { fn: 'memory::list', payload: { bank: SITE, ids: [expect.any(String)] } },
    ])
    expect(read(host).some((t) => t.includes('a page for each shop'))).toBe(true)
  })

  it('one that takes the place of another was not learnt, and with the old one back it was', async () => {
    const w = world()
    await page('root', w, {}, { env: { windowClass: 'wide', width: 1368, height: 900 } } as never)
    const today = () => (host.prop('table', 'columns') as { summary: { text: string } }[])[0].summary.text
    const learnt = () => [today(), read(host, 'show:new')[1]]
    expect(learnt()).toEqual(['5 new today', '17'])
    // As the page does it, with an answer that takes its time: it is learnt first.
    const { memory } = await theirs(w, 'memory::save', { bank: SHOP, text: 'Nadia owns billing.' })
    await host.tick(300)
    expect(learnt()).toEqual(['6 new today', '18'])
    const to = find(w, SHOP, 's5').revision
    await theirs(w, 'memory::supersede', { bank: SHOP, id: 's5', superseded_by: (memory as Json).id })
    await host.tick(300)
    expect(learnt()).toEqual(['5 new today', '17'])
    const { revision } = find(w, SHOP, 's5')
    await theirs(w, 'memory::restore', { memories: [{ bank: SHOP, id: 's5', revision, to }] })
    await host.tick(300)
    expect(learnt()).toEqual(['6 new today', '18'])
  })

  it('more changes at once than an answer has room for: a day of before says that it does not list them', async () => {
    const w = world()
    for (let i = 0; i < 200; i++) {
      const at = NOW - DAY * (2 + (i % 10)) - i
      const text = `Order ${i} ${'was packed by the night shift at dock nine, '.repeat(40)}`.slice(0, 1700)
      w.records[SHOP].push(memoryOf(`n${i}`, text, { created_at: at, updated_at: at, stated_at: at }))
    }
    await page('week', w)
    await host.select('bars', 4)
    expect(read(host, 'learnt')).not.toEqual(['0'])
    expect([shown(host, 'nothing'), host.prop('cut', 'visible')]).toEqual([false, false])
    for (let i = 0; i < 200; i++) await theirs(w, 'memory::update', { bank: SHOP, id: `n${i}`, again: true })
    await host.tick(1000)
    expect(called(host, 'memory::journal').at(-1)?.ids).toHaveLength(200)
    expect(read(host, 'learnt')).not.toEqual(['0'])
    expect(shown(host, 'nothing')).toBe(false)
    expect(read(host, 'cut')[0]).toMatch(/^Only what changed since /)
  })

  it('the days are read when a page that shows them opens', async () => {
    const w = large()
    await page('find', w)
    await theirs(w, 'memory::save', { bank: SITE, text: 'The site has a page for each shop now.' })
    await host.tick(500)
    const before = host.requests.length
    await host.mount('week')
    await host.tick(500)
    // And what the page asks for by itself: a conversation, and what was forgotten.
    const own = (c: { fn: string; payload: Json }) => c.fn === 'memory::transcript' || c.payload.include_superseded
    expect(since(before).filter((c) => !own(c))).toMatchObject([{ fn: 'memory::journal', payload: { bank: SITE } }])
    expect(read(host).some((t) => t.includes('a page for each shop'))).toBe(true)
  })

  it('new rules of one place: its rules', async () => {
    const w = large()
    await page('root', w)
    const before = host.requests.length
    w.rules[SITE] = [{ name: 'site', content: '- Never crop a photo.' }]
    await host.emitObserved('memory::on-bank-changed', { event_type: 'rules-changed', bank: SITE } as never)
    await host.tick(500)
    expect(since(before)).toMatchObject([{ fn: 'memory::rule::list', payload: { bank: SITE } }])
    expect(host.prop('memory', 'subtitle')).toContain('6 rules')
  })

  it('hundreds at once: the whole place, once', async () => {
    const w = large()
    await page('find', w)
    const before = called(host, 'memory::list').length
    for (let i = 0; i < 300; i++) await theirs(w, 'memory::delete', { bank: SHOP, id: `n${i}` })
    await host.tick(1000)
    const lists = called(host, 'memory::list').slice(before)
    expect(lists.every((p) => p.bank === SHOP && p.ids === undefined)).toBe(true)
    expect(lists.length).toBeLessThanOrEqual(8)
    await host.type('search', 'Order 299 was packed')
    expect(shown(host, `row:${SHOP}/n299`)).toBe(false)
  })

  it('an older worker, which reads a whole place, is understood', async () => {
    const w = world()
    await page('find', w, {}, {
      calls: {
        'memory::list': ({ ids: _, ...p }: Json, h: TestHost) => {
          const { live: __, ...answer } = answersOf(w)['memory::list'](p, h) as Json
          return JSON.parse(JSON.stringify(answer))
        },
      },
    } as never)
    await theirs(w, 'memory::delete', { bank: YOU, id: 'y10' })
    await theirs(w, 'memory::update', { bank: YOU, id: 'y11', text: 'Tomás turns seven in February.' })
    await host.tick(1000)
    await host.type('search', 'peanuts')
    expect(shown(host, `row:${YOU}/y10`)).toBe(false)
    await host.type('search', 'Tomás turns seven')
    expect(shown(host, `row:${YOU}/y11`)).toBe(true)
    expect(find(w, YOU, 'y11').text).toContain('February')
  })
})

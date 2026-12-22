/** What memory puts on Home. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { REVIEWER, SHOP, YOU } from './data'
import { app, called, find, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
const NONE = { main: [], [SHOP]: [], 'site-d4e5f6': [], [REVIEWER]: [] }
const BIG = ['you', 'made']
async function widget(name: string, params: object = {}, w: World = world(), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mountWidget(name, params as never, {
    size: BIG.includes(name) ? 'L' : 'M',
    w: 326,
    h: BIG.includes(name) ? 304 : 120,
  })
  await host.tick(400)
}

describe('widgets', () => {
  it('new today, beside two weeks', async () => {
    await widget('today')
    expect(read(host, 'today')).toEqual(['Memory', '5', 'new today'])
    expect(host.prop('today-spark', 'series')).toHaveLength(14)
    expect(host.prop('today', 'open')).toBe('week')
  })

  it('the first to run out, as a ring', async () => {
    await widget('next')
    expect(read(host, 'next-text')).toEqual(['#471 needs a second review from Mira.'])
    expect(host.prop('next', 'open')).toBe('ending')
    expect(host.prop('next', 'openParams')).toEqual({ bank: SHOP, id: 's8' })
  })

  it('is it still true: answered in a tap, and taken back', async () => {
    await widget('still')
    expect(read(host, 'still-text')).toEqual(['#471 needs a second review from Mira.'])
    await host.press('still-yes')
    expect(called(host, 'memory::update')).toEqual([expect.objectContaining({ id: 's8', again: true })])
    expect(read(host, 'still-text')).toEqual(['The warehouse portal has no API. Check it in a browser.'])
    await host.press('still-yes')
    expect(read(host, 'still-text')).toEqual(['The label printer jams when the day passes 200 orders.'])
    let last = ''
    while (shown(host, 'still-yes')) {
      last = read(host, 'still-text')[0]
      await host.press('still-yes')
    }
    expect(read(host, 'still-none')).toEqual(['Nothing else to ask now.'])
    await host.press('still-undo')
    expect(called(host, 'memory::restore')).toHaveLength(1)
    expect(read(host, 'still-text')).toEqual([last])
  })

  it('what is forgotten on its page is not asked about any more', async () => {
    const w = world()
    await widget('still', {}, w)
    await host.press('still-no')
    await host.press('forget')
    await host.tick(400)
    expect(find(w, SHOP, 's8').invalid_at).toBeDefined()
    expect(read(host, 'still-text')).toEqual(['The warehouse portal has no API. Check it in a browser.'])
  })

  it('seven days, up and down', async () => {
    await widget('week')
    expect(host.prop('week-widget', 'badge')).toBe('17 learnt, 5 dropped')
    expect((host.prop('week-bars', 'series') as number[][])[0]).toHaveLength(7)
  })

  it('about you, what is said most first', async () => {
    await widget('you')
    expect(read(host, 'you').slice(0, 2)).toEqual([
      'Said more, set bigger',
      'Ana wants small pull requests, one idea each.',
    ])
    expect(read(host, 'you').length).toBeGreaterThan(3)
  })

  it('a subject opens where it is', async () => {
    await widget('made')
    const items = host.prop('made-map', 'items') as { id: string; label: string; value: number }[]
    expect(items.reduce((n, t) => n + t.value, 0)).toBe(46)
    const releases = items.find((t) => t.label === 'releases')
    await host.select('made-map', String(releases?.id))
    expect(host.deck.at(-1)).toMatchObject({ name: 'find', params: { bank: SHOP, about: 'releases' } })
  })

  it('just learnt, each a tap from its page', async () => {
    await widget('latest')
    expect(host.prop('latest', 'badge')).toBe('Today')
    expect(shown(host, `latest:${YOU}/y4`)).toBe(true)
    await host.press(`latest:${YOU}/y4`)
    expect(host.deck.at(-1)).toMatchObject({ name: 'memory', params: { bank: YOU, id: 'y4' } })
  })

  it('a question of yours, and what would be told', async () => {
    await widget('ask', { question: 'Why did the stock sync fail?' })
    expect(read(host, 'ask-widget')).toEqual([
      'acme/shop',
      'Why did the stock sync fail?',
      '1',
      'The stock sync runs every 15 minutes and gives up after 30 seconds.',
      '2',
      'The stock sync always retries three times.',
    ])
    // Nobody pressed anything: it goes to no model.
    expect(called(host, 'memory::preview').map((p) => p.by_words)).toEqual([true])
  })

  it('with nothing to show, each says so', async () => {
    for (const [name, text] of [
      ['next', 'Nothing runs out'],
      ['you', 'It knows nothing about you yet'],
      ['made', 'It knows nothing yet'],
      ['latest', 'It learnt nothing yet'],
      ['ask', 'Ask it something here, and see what a chat would be told.'],
    ]) {
      host?.dispose()
      await widget(name, {}, world({ records: NONE }))
      expect(read(host, 'widget-empty')).toEqual([text])
    }
  })

  it('a worker that does not answer is said, once', async () => {
    await widget('today', {}, world({ broken: { 'memory::journal': new HostError('timeout', 'x') } }))
    expect(read(host, 'widget-error')).toEqual(['The memory worker took too long to answer.'])
  })
})

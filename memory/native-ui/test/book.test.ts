/** What it knows (M11 A): the book, a memory open in place, and what a tap writes. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { SHOP, SITE, YOU } from './data'
import { app, called, find, read, shown, undoing, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function book(w: World = world(), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('root')
}
const row = (bank: string, id: string) => `${bank}/${id}`
const open = (bank: string, id: string) => host.press(`text:${row(bank, id)}`)

describe('the book', () => {
  it('says how much it knows, and starts with what is about the person', async () => {
    await book()
    expect(host.prop('memory', 'title')).toBe('Memory')
    expect(host.prop('memory', 'subtitle')).toBe('46 memories, 5 rules')
    expect(read(host, 'about')).toEqual(['ABOUT YOU', 'Said more, set bigger'])
    expect(read(host, `row:${row(YOU, 'y1')}`)).toEqual([
      'Ana wants small pull requests, one idea each.',
      'Said 6 times, last today',
      'in every chat',
    ])
    expect(read(host, 'today')).toEqual(['5 new today', 'and 5 to look at'])
  })

  it('what was said more is bigger', async () => {
    await book()
    const size = (id: string) => host.prop(`text:${row(YOU, id)}`, 'role')
    expect(['y1', 'y7', 'y3', 'y13', 'y10'].map(size)).toEqual(['display', 'title', 'heading', 'strong', undefined])
    expect(['y1', 'y2', 'y7'].map((id) => host.prop(`text:${row(YOU, id)}`, 'size'))).toEqual([29, 23, undefined])
  })

  it('the places are the person, the repositories by size, the agents; one at a time', async () => {
    await book()
    expect(read(host, 'places')).toEqual(['You  15', 'acme/shop  22', 'acme/site  6', 'Reviewer  3'])
    await host.press(`place:${SHOP}`)
    expect(read(host, 'about')[0]).toBe('ABOUT ACME/SHOP')
    expect(shown(host, `row:${row(YOU, 'y1')}`)).toBe(false)
    expect(read(host, `row:${row(SHOP, 's6')}`)).toEqual([
      'Release 2.4 waits for #482.',
      'Said once, today',
      'new',
      'until 25 Dec',
    ])
    expect(read(host, `row:${row(SHOP, 's3')}`)).toContain('An agent’s note, today')
    expect(read(host, 'rules')).toEqual([
      'RULES, WORD FOR WORD',
      'In every chat here',
      expect.stringContaining('Ask before you touch the database.'),
    ])
  })

  it('opened, a memory says who said it, when and where', async () => {
    await book()
    await open(YOU, 'y3')
    expect(read(host, `open:${row(YOU, 'y3')}`).slice(0, 2)).toEqual([
      '“I stop at five, São Paulo time.”',
      'You, 3 Nov, in “Release 2.4”',
    ])
    await host.press(`place:${SHOP}`)
    await open(SHOP, 's3')
    expect(read(host, `open:${row(SHOP, 's3')}`).slice(0, 2)).toEqual([
      'Nobody said it. An agent wrote it down while it worked.',
      'Today 13:40, in “Fix the stock sync”',
    ])
  })

  it('that’s right counts it as said again, and undo takes it back', async () => {
    await book(world(), { ui: undoing })
    await open(YOU, 'y3')
    await host.press(`right:${row(YOU, 'y3')}`)
    expect(called(host, 'memory::update')).toEqual([
      { bank: YOU, id: 'y3', expected_memory: { revision: 3 }, again: true },
    ])
    expect(host.toasts[0]).toMatchObject({ text: 'Good. It counts as said again.' })
    await host.settle()
    expect(called(host, 'memory::restore')).toEqual([{ memories: [{ bank: YOU, id: 'y3', revision: 4, to: 3 }] }])
    expect(read(host, `row:${row(YOU, 'y3')}`)).toContain('Said 3 times, last 9 Dec')
  })

  it('forget takes it off the page at once', async () => {
    await book()
    await open(YOU, 'y10')
    await host.press(`forget:${row(YOU, 'y10')}`)
    expect(called(host, 'memory::delete')).toEqual([{ bank: YOU, id: 'y10', expected_memory: { revision: 1 } }])
    expect(shown(host, `row:${row(YOU, 'y10')}`)).toBe(false)
    expect(host.prop('memory', 'subtitle')).toBe('45 memories, 5 rules')
  })

  it('changed in place, the row keeps its count and shows the words that changed', async () => {
    await book()
    await open(YOU, 'y3')
    await host.press(`change:${row(YOU, 'y3')}`)
    expect(host.prop('save', 'enabled')).toBe(false)
    expect(shown(host, 'draft-diff')).toBe(true)
    expect(host.prop('draft-diff', 'visible')).toBe(false)
    const words = 'Ana lives in São Paulo and works from 09:00 to 17:00.'
    await host.type('draft', words)
    expect(host.prop('draft-diff', 'after')).toEqual([words])
    await host.press('save')
    expect(called(host, 'memory::correct')).toEqual([
      {
        bank: YOU,
        id: 'y3',
        expected_memory: { revision: 3 },
        text: words,
        reason: 'reworded by the person',
        keep_count: true,
      },
    ])
    expect(read(host, 'book')).toContain(words)
    expect(shown(host, 'draft')).toBe(false)
    expect(host.toasts[0]).toMatchObject({ text: 'Saved. New chats get the new words.' })
  })

  it('one changed by somebody else meanwhile says so and shows what is there', async () => {
    const w = world()
    await book(w)
    await open(YOU, 'y3')
    find(w, YOU, 'y3').text = 'Ana lives in Lisbon.'
    find(w, YOU, 'y3').revision = 4
    await host.press(`right:${row(YOU, 'y3')}`)
    expect(host.toasts[0]).toMatchObject({ text: 'It changed meanwhile. This is what it says now.' })
    expect(read(host, 'book')).toContain('Ana lives in Lisbon.')
  })

  it('follows the worker: a new memory comes in by itself', async () => {
    const w = world()
    await book(w)
    w.records[YOU].push({ ...find(w, YOU, 'y10'), id: 'y99', text: 'Ana drinks tea.' })
    await host.emitObserved('memory::on-item-changed', { event_type: 'created', bank: YOU, memory: {} })
    await host.tick(200)
    expect(read(host, 'book')).toContain('Ana drinks tea.')
    // Only the bank that changed is read again.
    expect(called(host, 'memory::list').map((p) => p.bank)).toEqual([YOU, SHOP, SITE, 'agent-reviewer', YOU])
  })

  it('without memories says how they come, and offers the first one', async () => {
    await book(world({ banks: [{ name: YOU, description: '' }], records: { [YOU]: [] }, rules: {} }))
    expect(read(host, 'empty')[0]).toBe('It knows nothing yet')
    await host.press('empty-new')
    expect(host.deck.at(-1)).toMatchObject({ name: 'new' })
  })

  it('an older worker, or one that is not there, is said once with a Retry', async () => {
    const w = world({ missing: new Set(['memory::journal']) })
    await book(w)
    expect(read(host, 'error')).toContain('The memory worker is not answering. It may be starting, or need an update.')
    w.broken = {}
    host.dispose()
    const slow = world({ broken: { 'memory::bank::list': new HostError('timeout', 'x') } })
    await book(slow)
    expect(read(host, 'error')).toContain('The memory worker took too long to answer.')
    slow.broken = {}
    await host.press('retry')
    expect(shown(host, 'book')).toBe(true)
  })
})

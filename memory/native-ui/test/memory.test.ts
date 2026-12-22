/** One memory (M12): how it is told, where it came from, what it used to say, and what a tap writes. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { REVIEWER, SHOP, SITE, YOU } from './data'
import { app, called, find, read, shown, undoing, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function memory(bank: string, id: string, w: World = world(), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('memory', { bank, id })
}
/** The sentence as it reads. */
const told = () =>
  (host.prop('told', 'parts') as (string | { text: string })[])
    .map((p) => (typeof p === 'string' ? p : `[${p.text}]`))
    .join(' ')
    .replace(/\u00a0/g, ' ')
    .replace(/ ([,.])/g, '$1')

describe('a way back that stops half way', () => {
  const FULL = new HostError('invocation_failed', 'the disk is full')

  it('is offered again until it is done', async () => {
    const w = world()
    let tries = 0
    const toast = ({ action }: { action?: string }) => {
      if (action === 'Undo') w.broken['memory::restore'] = FULL
      if (action === 'Try again' && ++tries === 2) delete w.broken['memory::restore']
      return true
    }
    await memory(SHOP, 's7', w, { ui: { toast } } as never)
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    await host.tick(400)
    const again = { text: 'Couldn’t undo: the disk is full', action: 'Try again' }
    expect(host.toasts).toMatchObject([{ action: 'Undo' }, again, again])
    expect(called(host, 'memory::restore')).toHaveLength(3)
    expect(find(w, SHOP, 's7').invalid_at).toBeUndefined()
    expect(told()).toContain('[acme/shop]')
  })

  it('but not when somebody changed it since', async () => {
    const w = world()
    await memory(SHOP, 's7', w, {
      ui: {
        toast: () => {
          Object.assign(find(w, SHOP, 's7'), { revision: 9 })
          return true
        },
      },
    } as never)
    await host.press('right')
    await host.tick(400)
    expect(host.toasts.map((t) => t.action)).toEqual(['Undo', undefined])
  })
})

describe('one memory', () => {
  it('its words, how it is told, and where it came from', async () => {
    await memory(SHOP, 's1')
    expect(host.prop('memory-page', 'title')).toBe('warehouse-api')
    expect(host.prop('memory-page', 'subtitle')).toBe('Memory · acme/shop')
    expect(read(host, 'words')).toEqual(['warehouse-api is slow around noon on Fridays.'])
    expect(read(host, 'meta')).toEqual(['Said 3 times, last today 11:52'])
    expect(told()).toBe('Tell it [when it comes up] in [acme/shop], until [I say otherwise].')
    expect(read(host, 'from')).toEqual([
      'WHERE IT CAME FROM',
      'Today 11:52',
      '“It’s the warehouse again. They are always slow around noon on Fridays.”',
      'Fix the stock sync',
      'Read more of it',
    ])
    await host.press('read-more')
    expect(read(host, 'from')).toContain('Then I’ll wait longer after each refusal.')
    await host.press('session')
    expect(host.chats).toEqual([{ session: 'chat-fix-the-stock-sync' }])
  })

  it('what it used to say, back to the first words, and what else is about the same', async () => {
    await memory(SHOP, 's1')
    expect(read(host, 'was')).toEqual([
      'IT USED TO SAY',
      'Newest first',
      '27 Nov',
      'warehouse-api is slow at noon.',
      '6 Nov',
      'The warehouse is slow at lunch time.',
    ])
    expect(read(host, 'also')).toEqual([
      'ALSO ABOUT WAREHOUSE-API',
      'The warehouse portal has no API. Check it in a browser.',
      'An agent’s note, today',
    ])
    await host.press(`also:${SHOP}/s3`)
    expect(host.deck.at(-1)).toMatchObject({ name: 'memory', params: { bank: SHOP, id: 's3' } })
  })

  it('told in every chat, it has no end; and back', async () => {
    await memory(SHOP, 's1', world(), { ui: undoing })
    await host.select('told', 'when')
    expect(read(host, 'gap').at(-1)).toBe(
      'It comes up when a message has two of its words, or means the same: warehouse, api, slow, around, noon, fridays.',
    )
    await host.press('pick:In every chat')
    expect(called(host, 'memory::update')).toEqual([
      { bank: SHOP, id: 's1', expected_memory: { revision: 3 }, pinned: true },
    ])
    expect(host.toasts[0]).toMatchObject({ text: 'Saved. The next chat follows it.' })
    await host.settle()
    expect(told()).toBe('Tell it [when it comes up] in [acme/shop], until [I say otherwise].')
  })

  it('a week from now is an end with a day; one that names a pull request always has one', async () => {
    await memory(SHOP, 's1')
    await host.select('told', 'end')
    await host.press('pick:A week from now')
    expect(called(host, 'memory::update')[0]).toMatchObject({ week: true })
    expect(told()).toBe('Tell it [when it comes up] in [acme/shop], until [Friday 25].')
    expect(host.prop('pick:A week from now', 'selected')).toBe(true)
    host.dispose()

    await memory(SHOP, 's6')
    await host.select('told', 'end')
    expect(host.prop('pick:I say otherwise', 'enabled')).toBe(false)
    expect(read(host, 'gap').at(-1)).toMatch(/^It names a ticket, a pull request or a commit/)
  })

  it('moved to another place, the page goes with it, and undo brings both back', async () => {
    let back = false
    const w = world()
    await memory(SHOP, 's1', w, { ui: { toast: () => back } })
    await host.select('told', 'where')
    expect(read(host, 'gap')).toEqual([
      'Any repository',
      'acme/shop',
      'acme/site',
      'Only the reviewer',
      'Told only in chats that work in this repository.',
    ])
    back = true
    await host.press('pick:Only the reviewer')
    expect(called(host, 'memory::move')).toEqual([
      { id: 's1', from: SHOP, to: REVIEWER, expected_memory: { revision: 3 } },
    ])
    await host.settle()
    expect(called(host, 'memory::restore')[0]).toEqual({
      memories: [
        { bank: SHOP, id: 's1', revision: 4, to: 3 },
        { bank: REVIEWER, id: 's1', revision: 0 },
      ],
    })
    expect(told()).toContain('[acme/shop]')
    expect(find(w, SHOP, 's1').invalid_at).toBeUndefined()
  })

  it('moved, the page says the new place', async () => {
    await memory(SHOP, 's1')
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    expect(told()).toContain('in [acme/site]')
    expect(host.prop('memory-page', 'subtitle')).toBe('Memory · acme/site')
    expect(find(world(), SITE, 't1')).toBeDefined()
  })

  it('new words say what they change, and when it comes up from then on', async () => {
    await memory(SHOP, 's1')
    await host.press('change')
    await host.type('draft', 'warehouse-api is slow until 14:00 on Fridays.')
    expect(read(host, 'changes')).toEqual([
      'WHAT CHANGES',
      'Comes up with',
      '+ until',
      'and no more with',
      'around',
      'noon',
    ])
    await host.press('save')
    expect(read(host, 'words')).toEqual(['warehouse-api is slow until 14:00 on Fridays.'])
    // The words that were there are the newest of what it used to say.
    expect(read(host, 'was').slice(2, 4)).toEqual(['18 Dec', 'warehouse-api is slow around noon on Fridays.'])
    expect(read(host, 'meta')).toEqual(['Said 3 times, last just now'])
  })

  it('forgotten, it says so and can come back', async () => {
    await memory(YOU, 'y10')
    await host.press('forget')
    expect(read(host, 'left')[0]).toBe('Forgotten just now')
    expect(read(host, 'meta')).toEqual(['Not told to anybody'])
    expect(shown(host, 'told')).toBe(false)
    await host.press('bring-back')
    expect(called(host, 'memory::update').at(-1)).toEqual({
      bank: YOU,
      id: 'y10',
      expected_memory: { revision: 2 },
      again: true,
    })
    expect(shown(host, 'told')).toBe(true)
  })

  it('one that was replaced long ago leads to what it says now', async () => {
    await memory(SHOP, 'x6')
    expect(read(host, 'left')[0]).toBe('Replaced 8 Dec')
    expect(host.prop('bring-back', 'visible')).toBe(false)
    await host.press('into')
    expect(host.deck.at(-1)).toMatchObject({ params: { bank: SHOP, id: 's15' } })
  })

  it('without the conversation, it says what is known, never a sentence nobody said', async () => {
    await memory(SHOP, 's1', world({ titles: {}, source: { s1: { lines: [], missing: 'session_not_found' } } }))
    expect(read(host, 'without')).toEqual(['The conversation was deleted.'])
    host.dispose()
    await memory(SHOP, 's3')
    expect(read(host, 'without')).toEqual(['Nobody said it. An agent wrote it down while it worked.'])
  })

  it('its words and its id can be copied', async () => {
    const picks = [0, 1]
    await memory(SHOP, 's1', world(), { ui: { actionMenu: () => picks.shift() ?? -1 } })
    await host.press('more')
    await host.press('more')
    expect(host.clipboard).toEqual(['warehouse-api is slow around noon on Fridays.', 's1'])
  })

  it('one that was never there', async () => {
    await memory(SHOP, 'nope')
    expect(shown(host, 'not-here')).toBe(true)
  })

  it('each of its old words has the day it began to say them', async () => {
    await memory(SHOP, 's15')
    for (const words of ['Prices are stored in cents.', 'Prices are stored in cents, as integers.']) {
      await host.press('change')
      await host.type('draft', words)
      await host.press('save')
    }
    expect(read(host, 'was')).toEqual([
      'IT USED TO SAY',
      'Newest first',
      '18 Dec',
      'Prices are stored in cents.',
      '8 Dec',
      'Prices are stored in cents, never as decimals.',
      '12 Nov',
      'Prices are stored as decimals.',
    ])
  })

  it('reworded, moved and then forgotten, it is the last words that left', async () => {
    const w = world()
    await memory(SHOP, 's4', w)
    await host.press('change')
    await host.type('draft', 'The stock sync always retries five times.')
    await host.press('save')
    await host.select('told', 'where')
    await host.press('pick:acme/site')
    await host.press('forget')
    expect(read(host, 'words')).toEqual(['The stock sync always retries five times.'])
    expect(read(host, 'left')[0]).toBe('Forgotten just now')
    await host.press('bring-back')
    expect(host.prop('memory-page', 'subtitle')).toBe('Memory · acme/site')
    expect(read(host, 'words')).toEqual(['The stock sync always retries five times.'])
  })
})

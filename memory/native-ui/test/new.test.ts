/** Something to remember (M13): what it already knows, how it is told, and the way back. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { SHOP, YOU } from './data'
import { app, called, find, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function sheet(params: object = {}, w: World = world(), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount('new', params as never)
}

describe('tell it something', () => {
  it('starts empty, with ideas that fill the field', async () => {
    await sheet()
    expect(host.prop('remember', 'enabled')).toBe(false)
    await host.press('idea:1')
    expect(host.prop('text', 'value')).toBe('Never put a customer’s name in a test.')
    expect(shown(host, 'told')).toBe(true)
    expect(host.prop('ideas', 'visible')).toBe(false)
  })

  it('shows the closest thing it knows; both are true until the person says', async () => {
    await sheet({ bank: SHOP })
    await host.type('text', 'Mira answers for billing while Leo is away, 4 to 15 January.')
    await host.tick(200)
    expect(read(host, 'knows')).toEqual([
      'IT ALREADY KNOWS',
      'Leo owns billing. Ask him about invoices.',
      'acme/shop · Said 4 times, last Mon',
    ])
    expect(read(host, 'keywords')).toEqual([
      'IT COMES UP WHEN YOU SAY',
      'Two of these',
      'mira',
      'answers',
      'billing',
      'while',
      'leo',
      'away',
      'january',
    ])
    await host.press('remember')
    expect(called(host, 'memory::save')).toEqual([
      {
        bank: SHOP,
        text: 'Mira answers for billing while Leo is away, 4 to 15 January.',
        pinned: false,
        tags: [],
        entities: [],
      },
    ])
    expect(called(host, 'memory::supersede')).toEqual([])
    expect(read(host, 'saved')).toEqual([
      'It will remember',
      'Mira answers for billing while Leo is away, 4 to 15 January.',
      'Told when it comes up in acme/shop',
    ])
  })

  it('in the place of the other one, undo gives both back', async () => {
    const w = world()
    await sheet({ bank: SHOP, text: 'Mira owns billing now. Ask her about invoices.' }, w)
    await host.tick(700)
    await host.select('keep', 1)
    await host.press('remember')
    expect(called(host, 'memory::supersede')).toEqual([
      { bank: SHOP, id: 's5', superseded_by: 'new1', expected_memory: { revision: 4 } },
    ])
    expect(shown(host, 'replaced')).toBe(true)
    await host.press('undo')
    expect(called(host, 'memory::restore')).toEqual([
      {
        memories: [
          { bank: SHOP, id: 's5', revision: 5, to: 4 },
          { bank: SHOP, id: 'new1', revision: 0 },
        ],
      },
    ])
    expect(find(w, SHOP, 's5').invalid_at).toBeUndefined()
    // The words are still there to be said otherwise.
    expect(shown(host, 'text')).toBe(true)
  })

  it('told in every chat, for a week, in another place', async () => {
    await sheet()
    await host.type('text', 'The office is closed on Monday.')
    await host.select('told', 'end')
    await host.press('pick:A week from now')
    await host.select('told', 'where')
    await host.press('pick:acme/shop')
    await host.press('remember')
    expect(called(host, 'memory::save')[0]).toMatchObject({ bank: SHOP, tags: ['transient'] })
    await host.press('another')
    await host.type('text', 'Ana drinks tea.')
    await host.select('told', 'when')
    await host.press('pick:In every chat')
    expect(host.prop('keywords', 'visible')).toBe(false)
    await host.press('remember')
    expect(called(host, 'memory::save')[1]).toMatchObject({ pinned: true, tags: [], bank: SHOP })
  })

  it('about the person, it says so to the worker, and every repository is told', async () => {
    await sheet()
    await host.type('text', 'Ana drinks tea in the morning.')
    await host.press('remember')
    expect(called(host, 'memory::save')[0]).toMatchObject({ bank: YOU, entities: ['user'] })
  })

  it('words it had are said again, not kept twice', async () => {
    await sheet({ text: 'Ana is allergic to peanuts.' })
    await host.press('remember')
    expect(read(host, 'saved')[0]).toBe('It knew that. It counts as said again')
  })

  it('a save that fails keeps the words', async () => {
    await sheet(
      { text: 'Ana drinks tea.' },
      world({ broken: { 'memory::save': new HostError('invocation_failed', 'the disk is full') } }),
    )
    await host.press('remember')
    expect(host.toasts[0]).toMatchObject({ text: 'Couldn’t remember it: the disk is full' })
    expect(shown(host, 'text')).toBe(true)
    await host.tick(500)
    expect(host.prop('remember', 'loading')).toBe(false)
  })
})

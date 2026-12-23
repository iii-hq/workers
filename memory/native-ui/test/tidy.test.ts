/** What is worth a look (M15), and what runs out (M16). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { REVIEWER, SHOP } from './data'
import { app, called, find, read, shown, type World, world } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})
async function page(name: string, w: World = world(), options: Parameters<typeof app>[1] = {}) {
  host = await app(w, options)
  await host.mount(name)
}

describe('to look at', () => {
  it('asks one thing at a time, and says why', async () => {
    await page('tidy')
    expect(host.prop('tidy', 'subtitle')).toBe('1 of 5')
    expect(read(host, 'question').slice(0, 2)).toEqual([
      'Two answers about backup',
      'Same subject, other numbers. Which one should a chat be told?',
    ])
    expect(read(host, 'choice:0')).toEqual([
      'Postgres is backed up every 6 hours.',
      'Nobody said it. An agent wrote it down while it worked.',
      'An agent’s note, today 13:20 · acme/shop',
    ])
    expect(read(host, 'next')).toContain('4 more')
  })

  it('the one kept takes the place of the other', async () => {
    await page('tidy')
    await host.press('choice:1')
    await host.press('yes')
    expect(called(host, 'memory::supersede')).toEqual([
      {
        bank: SHOP,
        id: 's10',
        superseded_by: 's9',
        reinforce: false,
        expected_memory: { revision: 1 },
        expected_superseded_by: { revision: 1 },
      },
    ])
    expect(host.toasts[0]).toMatchObject({ text: 'Kept “Postgres is backed up at 03:00.”' })
    expect(host.prop('tidy', 'subtitle')).toBe('2 of 5')
  })

  it('both are true: nothing is written, and it is not asked again', async () => {
    const w = world()
    await page('tidy', w)
    await host.press('no')
    expect(called(host, 'memory::supersede')).toEqual([])
    const kept = host.storage.get('kept')
    host.dispose()
    await page('tidy', w, { storage: { kept } as never })
    expect(read(host, 'question')[0]).toBe('Said twice, in other words')
  })

  it('answered to the end, it says what was done, and each can be taken back', async () => {
    const w = world()
    await page('tidy', w)
    for (let i = 0; i < 5; i++) await host.press('yes')
    expect(host.prop('tidy', 'subtitle')).toBe('5 of 5, done')
    expect(read(host, 'over').filter((t) => t !== 'Undo')).toEqual([
      'That’s it for now',
      'What you kept will not be asked again.',
      '1 more to look at',
      'WHAT YOU DID',
      'Postgres is backed up every 6 hours.',
      'Kept “Postgres is backed up every 6 hours.”',
      'Releases leave on Fridays, before 16:00.',
      'Joined, said 4 times now',
      '#471 needs a second review from Mira.',
      'Told for 7 more days',
      'The warehouse portal has no API. Check it in a browser.',
      'You said it is right',
      'The label printer jams when the day passes 200 orders.',
      'Still true',
    ])
    expect(find(w, SHOP, 's7').corroboration).toBe(3)
    const twice = host.findAll({ type: 'Button' }).find((b) => String(b.props?.testTag).startsWith('undo:twice'))
    await host.press(String(twice?.props?.testTag))
    expect(find(w, SHOP, 's7').corroboration).toBe(2)
    expect(find(w, SHOP, 's13').invalid_at).toBeUndefined()
    expect(read(host, 'question')[0]).toBe('Said twice, in other words')
  })

  it('more of them is another round', async () => {
    await page('tidy')
    for (let i = 0; i < 5; i++) await host.press('yes')
    await host.press('more')
    expect(host.prop('tidy', 'subtitle')).toBe('1 of 1')
    expect(read(host, 'choice:0')[0]).toBe('mailer opens a connection for each email, so a burst can be refused.')
  })

  it('later leaves it for the end', async () => {
    await page('tidy')
    await host.press('later')
    expect(read(host, 'question')[0]).toBe('Said twice, in other words')
    expect(host.prop('tidy', 'subtitle')).toBe('1 of 5')
  })

  it('nothing to look at says so', async () => {
    await page('tidy', world({ records: { main: [], [SHOP]: [], 'site-d4e5f6': [], [REVIEWER]: [] } }))
    expect(read(host, 'over')[0]).toBe('Nothing to look at')
    await host.press('back-to')
  })
})

describe('what runs out', () => {
  it('the soonest first, each on its days, and the one picked under them', async () => {
    await page('ending')
    expect(read(host, 'head')).toEqual(['2 go by Monday'])
    const tracks = host.prop('lanes', 'tracks') as {
      label: string
      detail: string
      detailTone?: string
      muted?: boolean
    }[]
    // The first to go asks for attention, and the one that went for none.
    expect(tracks.map((t) => t.detailTone ?? null)).toEqual(['warning', null, null, null, null, null])
    expect(tracks.map((t) => t.muted)).toEqual([false, false, false, false, false, true])
    expect(tracks.map((t) => [t.label, t.detail])).toEqual([
      ['#471 needs a second review from Mira.', 'in 2 days'],
      ['Leo is on call this week.', 'in 3 days'],
      ['#479 is on hold until the new photos arrive.', 'in 5 days'],
      ['Mira is at the trade fair until Monday.', 'in 6 days'],
      ['Release 2.4 waits for #482.', 'in 7 days'],
      ['#466 broke the label printer.', 'not told'],
    ])
    expect(read(host, 'fate').slice(0, 2)).toEqual([
      '#471 needs a second review from Mira.',
      'Said once, Sun. Told until Sunday 20, then no more.',
    ])
    expect(host.prop('stay', 'visible')).toBe(false)
  })

  it('still true gives it a week more; one without a number can stay for good', async () => {
    await page('ending')
    await host.press('still')
    expect(called(host, 'memory::update')[0]).toMatchObject({ id: 's8', again: true })
    await host.select('lanes', `${SHOP}/s17`)
    await host.press('stay')
    expect(called(host, 'memory::update')[1]).toMatchObject({ id: 's17', week: false })
    expect(host.toasts.at(-1)).toMatchObject({ text: 'It stays until you say otherwise.' })
    expect((host.prop('lanes', 'tracks') as { id: string }[]).some((t) => t.id === `${SHOP}/s17`)).toBe(false)
  })

  it('one that ended can be told again', async () => {
    await page('ending')
    await host.select('lanes', `${SHOP}/s19`)
    expect(read(host, 'fate')).toContain('No chat is told it since Wednesday 16.')
    expect(read(host, 'fate')).toContain('Tell it again')
    await host.press('drop')
    expect(called(host, 'memory::delete')).toEqual([{ bank: SHOP, id: 's19', expected_memory: { revision: 1 } }])
  })

  it('nothing that ends', async () => {
    const records = { main: [], [SHOP]: [], 'site-d4e5f6': [], [REVIEWER]: [] }
    await page('ending', world({ records }))
    expect(read(host, 'none')[0]).toBe('Nothing runs out')
    expect(shown(host, 'fate')).toBe(false)
  })
})

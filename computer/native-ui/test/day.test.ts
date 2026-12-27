/** What they did, wide (D19). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { ACTS, act, at, DESK, NOW, SANDBOX } from './data'
import { acme, app, called, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const MORNING = { id: 'chat-9', name: 'Missing deliveries' }
const [ELEVEN, LATER] = [
  act(SANDBOX, at(11, 38), { action: 'click', x: 300, y: 300, conversation: MORNING, changed: false }),
  act(SANDBOX, at(11, 45), { action: 'type', characters: 37, conversation: MORNING }),
]
const YESTERDAY = act(DESK, at(14, 26) - 30 * 3600_000, { action: 'press', keys: ['enter'] })

async function day(params = {}, world: World = acme({ acts: [...ACTS, LATER, ELEVEN, YESTERDAY] })): Promise<World> {
  host = await app(world, { env: { width: 1366, height: 850, windowClass: 'wide' } })
  await host.mount('did', params as never)
  await host.tick(100)
  return world
}
type Track = { id: string; label: string; detail?: string; marks: { id: string; at: number; for: number }[] }
const tracks = () => host.prop('day', 'tracks') as Track[]
const rows = () =>
  host
    .findAll({ type: 'ListRow' })
    .filter((n) => String(n.props?.testTag).startsWith('act-'))
    .map((n) => [n.props?.title, n.props?.subtitle, n.props?.selected === true])

describe('the last 24 hours', () => {
  it('a lane per computer, a mark per piece of work, and which got stuck', async () => {
    await day()
    expect(read(host).slice(0, 2)).toEqual(['What they did', 'The last 24 hours'])
    expect(tracks().map((t) => [t.label, t.marks.length, t.detail])).toEqual([
      ['Sandbox', 2, 'Got stuck'],
      ['This Mac', 1, undefined],
      ['packing-desk', 1, undefined],
    ])
    expect([host.prop('day', 'from'), host.prop('day', 'to')]).toEqual([at(11, 38), NOW])
    // The newest piece is the one that is looked at, at its newest act.
    expect(host.prop('work', 'text')).toBe('Count shelf C')
    expect(host.prop('said', 'text')).toBe(', nothing changed, 3rd time')
  })

  it('a press on a mark opens that piece, in the order it was done', async () => {
    await day()
    const morning = tracks()[0].marks[1]
    await host.select('day', 'c2-1', morning.id)
    expect(host.prop('work', 'text')).toBe('Missing deliveries')
    expect(rows()).toEqual([
      ['Clicked on the left', 'Nothing changed', false],
      ['Typed 37 characters', 'The screen changed', true],
    ])
    expect(host.prop('next', 'enabled')).toBe(false)
    await host.press('previous')
    expect(host.prop('title', 'text')).toBe('Clicked on the left')
    await host.select('side', 0)
    expect(host.prop('picture', 'file')).toMatchObject({ payload: { id: `c2-1-${ELEVEN.id}b` } })
  })

  it('comes from another page at the act that was pressed there', async () => {
    await day({ computer: 'c2-1', act: ELEVEN.id })
    expect(host.prop('work', 'text')).toBe('Missing deliveries')
    expect(host.prop('title', 'text')).toBe('Clicked on the left')
  })

  it('a long piece shows the rows around the act that is looked at, and says which', async () => {
    const long = Array.from({ length: 60 }, (_, i) =>
      act(SANDBOX, NOW - i * 5000, { action: 'click', x: 10 + i, y: 10, conversation: MORNING, changed: true }),
    )
    await day({}, acme({ acts: long }))
    expect(host.prop('which', 'text')).toBe('49 to 60 of 60. The arrows go through all of them.')
    expect(rows()).toHaveLength(12)
    for (let i = 0; i < 12; i++) await host.press('previous')
    expect(host.prop('which', 'text')).toMatch(/^25 to 48 of 60/)
    expect(rows().at(-1)?.[2]).toBe(true)
  })

  it('shares the picture that is on screen', async () => {
    await day()
    await host.press('share')
    expect(host.shared.at(-1)).toMatchObject({ filename: 'sandbox.jpg' })
  })
})

describe('the days before', () => {
  it('goes back as far as the list is kept, and says when there was nothing', async () => {
    await day()
    expect(host.prop('later', 'enabled')).toBe(false)
    await host.press('earlier')
    await host.tick(100)
    expect(read(host)[1]).toBe('The day before')
    expect(called(host, 'computer::journal::list').at(-1)).toMatchObject({ since: NOW - 48 * 3600_000 })
    expect(tracks().map((t) => t.label)).toEqual(['packing-desk'])
    await host.press('earlier')
    await host.tick(100)
    expect(visible(host, 'empty-day')).toBe(true)
    await host.press('later')
    await host.press('later')
    await host.tick(100)
    expect(host.prop('work', 'text')).toBe('Count shelf C')
  })

  it('not further than that', async () => {
    const world = acme()
    world.keeps = { ...world.keeps, days: 2 }
    await day({}, world)
    await host.press('earlier')
    expect(host.prop('earlier', 'enabled')).toBe(false)
  })

  it('with the list turned off there is nothing to look at, and how to turn it on', async () => {
    const world = acme()
    world.keeps = { ...world.keeps, enabled: false }
    await day({}, world)
    expect(read(host, 'empty')).toContain('What they do is not remembered')
    expect(visible(host, 'remember')).toBe(true)
  })
})

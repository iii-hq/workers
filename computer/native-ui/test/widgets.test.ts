/** What the computers put on Home. */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { act, NOW, SANDBOX } from './data'
import { acme, acts, app, called, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const CELLS = {
  S: { size: 'S', w: 146, h: 120 },
  M: { size: 'M', w: 326, h: 120 },
  L: { size: 'L', w: 326, h: 300 },
} as const
const ALL = [
  ['one', ['S', 'L']],
  ['needs', ['S', 'M']],
  ['did', ['M', 'L']],
  ['screens', ['M', 'L']],
  ['minutes', ['M']],
] as const

async function home(id: string, size: keyof typeof CELLS, world: World = acme()): Promise<World> {
  host = await app(world)
  await host.mountWidget(id, {}, CELLS[size])
  await host.tick(100)
  return world
}
const frame = (tag: string) => host.find(tag).props ?? {}

describe('every widget', () => {
  for (const [id, sizes] of ALL) {
    it(`${id}: before the answer, with none open, and when it can’t be read`, async () => {
      for (const size of sizes) {
        await home(id, size, acme({ sessions: [], acts: [] }))
        expect(visible(host, 'widget-empty') || host.prop('count', 'text') === '0').toBe(true)
        host.dispose()
      }
      const world = acme()
      world.broken['computer::sessions::list'] = new HostError('timeout', 'no answer')
      await home(id, sizes[0], world)
      expect(host.prop('widget-error', 'text')).toBe('It didn’t answer in time.')
    })
  }

  it('all of them read the worker once', async () => {
    host = await app(acme())
    for (const [id, sizes] of ALL) await host.mountWidget(id, {}, CELLS[sizes[0]])
    await host.tick(100)
    expect(called(host, 'computer::sessions::list')).toHaveLength(1)
    expect(called(host, 'computer::journal::list')).toHaveLength(1)
    // A picture a minute of each, never a live screen.
    expect(host.findAll({ type: 'RemoteScreen' })).toEqual([])
  })
})

describe('on a computer', () => {
  it('its picture, what goes on, and the way to it', async () => {
    const world = await home('one', 'L')
    expect(frame('one')).toMatchObject({ title: 'Sandbox', open: 'live', openParams: { session: 'c2' } })
    expect(host.prop('state', 'text')).toBe('The last 3 clicks changed nothing')
    expect(host.prop('thumb-c2', 'point')).toEqual({ x: 127 / 1280, y: 410 / 800, tone: 'attention' })
    await host.press('wheel')
    await host.tick(100)
    expect(host.deck.map((c) => [c.name, c.params]).at(-1)).toEqual(['wheel', { session: 'c2' }])
    expect(world.sessions[1].hold).toBeDefined()
  })

  it('small, it has no buttons, and moves on with what is done', async () => {
    const world = await home('one', 'S')
    expect(visible(host, 'wheel')).toBe(false)
    expect(host.prop('state', 'text')).toBe('Stuck')
    await acts(host, world, act(SANDBOX, NOW + 1000, { action: 'click', x: 600, y: 100 }))
    expect(host.prop('state', 'text')).toBe('An agent clicked now')
  })
})

describe('needs you', () => {
  it('how many, or the question first', async () => {
    await home('needs', 'S')
    expect([host.prop('count', 'text'), frame('needs').tone]).toEqual(['2', 'attention'])
    expect(read(host, 'needs')).toContain('computers need you')
    host.dispose()
    await home('needs', 'M')
    expect(frame('needs')).toMatchObject({ title: 'This Mac', badge: '1 of 2', open: 'now' })
    expect(host.prop('needs-text', 'text')).toBe('What goes in “Shelf”?')
    await host.press('needs-go')
    expect(host.deck.at(-1)).toMatchObject({ name: 'task', params: { session: 'c1' } })
  })

  it('one that is stuck: the wheel', async () => {
    await home('needs', 'M', acme({ sessions: [SANDBOX] }))
    expect(host.prop('needs-text', 'text')).toBe('The last 3 clicks changed nothing')
    await host.press('needs-go')
    expect(host.deck.at(-1)?.name).toBe('wheel')
  })
})

describe('the rest', () => {
  it('what they did: as many as fit', async () => {
    await home('did', 'L')
    expect(host.findAll({ type: 'ListRow' })).toHaveLength(4)
    // Each with the part of the screen it touched, and the pointer on it: not one that has no place.
    const points = host.findAll({ type: 'Image' }).map((image) => image.props?.point)
    expect(points).toEqual([{ x: 127 / 1280, y: 410 / 800, tone: 'attention' }, undefined, undefined, undefined])
    host.dispose()
    await home('did', 'M')
    expect(host.findAll({ type: 'ListRow' })).toHaveLength(1)
  })

  it('every computer: who is stuck, who waits, who is quiet', async () => {
    await home('screens', 'M')
    expect(frame('screens').badge).toBe('3 open')
    expect(read(host, 'screens')).toEqual(expect.arrayContaining(['Stuck', 'Waits for you', 'Quiet for 8 min']))
  })

  it('the last 5 minutes: a mark each, and where nothing came of them', async () => {
    await home('minutes', 'M')
    expect(frame('minutes').badge).toBe('9 on Sandbox')
    const { from, to, highlights } = host.find('marks').props as { from: number; to: number; highlights: unknown[] }
    expect(to - from).toBe(300_000)
    expect(highlights).toHaveLength(1)
    expect(host.prop('minutes-said', 'text')).toBe('The last 3 clicks changed nothing')
  })
})

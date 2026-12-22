/** What needs the person, first (D11 B). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { DESK, SANDBOX } from './data'
import { acme, app, called, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function now(world: World = acme()): Promise<World> {
  host = await app(world)
  await host.mount('now')
  await host.tick(100)
  return world
}

describe('what needs the person', () => {
  it('a card each: the question with its answer, and the place where nothing happens', async () => {
    await now()
    expect(host.prop('need', 'text')).toBe('Two computers need you')
    expect(read(host, 'ask-c1').slice(0, 2)).toEqual([
      'What goes in “Shelf”?',
      'This Mac stopped here. Your task: delivery 4418 is on the stock sheet.',
    ])
    expect(read(host, 'stuck-c2').slice(0, 2)).toEqual(['Sandbox', 'The last 3 clicks changed nothing'])
    const [place] = host.findAll({ type: 'Image' }, { within: host.find('stuck-c2').id })
    expect(place.props?.point).toEqual({ x: 127 / 1280, y: 410 / 800, tone: 'attention' })
    await host.type('answer-text', 'C-14')
    await host.press('go-on')
    await host.tick(100)
    expect(called(host, 'computer::run')).toHaveLength(1)
    expect(host.prop('need', 'text')).toBe('One computer needs you')
  })

  it('is a press away from the wall, and the wall from it', async () => {
    host = await app(acme())
    await host.mount('root')
    await host.tick(10)
    await host.press('notice')
    expect(host.deck.at(-1)?.name).toBe('now')
    await host.press('every-screen')
    expect(host.deck).toHaveLength(1)
  })

  it('helping it is taking the wheel', async () => {
    await now()
    await host.press('help')
    await host.tick(10)
    expect(host.deck.at(-1)).toMatchObject({ name: 'wheel', params: { session: 'c2' } })
  })

  it('a mark shows what was done from there back', async () => {
    await now()
    const first = () => host.findAll({ type: 'ListRow' })[0].props?.title
    expect(first()).toBe('Clicked here 3 times')
    const bars = host.prop('bars', 'series') as (number | null)[]
    await host.select(
      'bars',
      bars.findIndex((b) => b !== null),
    )
    expect(first()).toBe('Pressed Enter')
  })

  it('nobody: it says so, and what would be here', async () => {
    await now(acme({ sessions: [DESK], acts: [] }))
    expect(host.prop('need', 'text')).toBe('Nobody needs you')
    expect(visible(host, 'calm') && visible(host, 'quiet')).toBe(true)
  })

  it('more than there are words for', async () => {
    const asking = (id: string) => ({
      ...SANDBOX,
      session_id: id,
      computer: `${id}-1`,
      run: { run: id, stage: 'asking' },
    })
    await now(acme({ sessions: ['a', 'b', 'c', 'd'].map(asking), tasks: {} }))
    expect(host.prop('need', 'text')).toBe('4 computers need you')
  })
})

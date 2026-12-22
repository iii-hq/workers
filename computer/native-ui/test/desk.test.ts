/** A wide window (D18). */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { ACTS, act, DESK, NOW, SANDBOX } from './data'
import { acme, acts, app, called, read, shaping, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function desk(world: World = acme(), width = 1366, page = 'root', params = {}): Promise<World> {
  host = await app(world, { env: { width, height: 850, windowClass: 'wide' } })
  await host.mount(page, params as never)
  // As long as a person needs to go for a button that has just appeared.
  await host.tick(500)
  return world
}
const holds = () => called(host, 'computer::sessions::hold')
const deck = () => host.deck.map((c) => [c.name, c.params])

describe('a wide window', () => {
  it('has every computer, the one in use live, and who waits', async () => {
    await desk()
    expect(host.prop('main-name', 'text')).toBe('Sandbox')
    expect(host.prop('main-state', 'text')).toBe('The last 3 clicks changed nothing')
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
    expect(['screen-c1', 'screen-c2', 'screen-c3'].every((s) => visible(host, s))).toBe(true)
    expect(host.prop('screen-c2', 'selected')).toBe(true)
    expect(read(host, 'ask-c1').slice(0, 2)).toEqual([
      'What goes in “Shelf”?',
      'A task on This Mac waits: delivery 4418 is on the stock sheet.',
    ])
    expect(host.prop('acts-title', 'text')).toBe('ON SANDBOX')
  })

  it('shows when it was, where nothing came of it, and the last things as pictures', async () => {
    await desk()
    const lately = host.find('lately').props as {
      from: number
      to: number
      tracks: { marks: { at: number }[] }[]
      highlights: { at: number; for: number }[]
    }
    const mine = ACTS.filter((a) => a.computer === 'c2-1')
    expect(lately.tracks[0].marks).toHaveLength(mine.length)
    expect(lately.highlights).toMatchObject([{ at: mine[2].timestamp, for: 30_000 }])
    // Never an hour that hasn't come.
    expect(lately.to).toBeLessThan(NOW + 60_000)
    expect(read(host, 'crops').at(-1)).toBe('Clicked here 3 times')
  })

  it('half of a foldable has room for the name, every button and every key', async () => {
    /** Whether two of them are in one line: not only side by side with everything else. */
    const inLine = (one: string, other: string) =>
      host
        .findAll({ type: 'Row' })
        .filter((row) => !host.findAll('screens', { within: row.id }).length)
        .some((row) => [one, other].every((tag) => host.findAll(tag, { within: row.id }).length > 0))
    for (const [width, together] of [
      [735, false],
      [1366, true],
    ] as const) {
      await desk(acme(), width)
      expect(['near', 'stop', 'wheel', 'more'].every((tag) => visible(host, tag))).toBe(true)
      expect(inLine('main-name', 'stop')).toBe(together)
      await host.press('wheel')
      await host.tick(500)
      expect(inLine('key-esc', 'chord-copy')).toBe(together)
      if (!together) host.dispose()
    }
  })

  it('takes the wheel in its place, and gives it back when another one is looked at', async () => {
    await desk()
    expect(holds()).toEqual([])
    await host.press('wheel')
    await host.tick(500)
    expect(host.prop('main-state', 'text')).toBe('You are in control, 0:00. No agent of a chat can click or look')
    expect(host.prop('watched', 'text')).toBe('A program on the computer that runs iii can still watch.')
    expect(host.prop('wheel-screen', 'mode')).toBe('interact')
    expect(visible(host, 'crops')).toBe(false)
    await host.press('key-tab')
    expect(called(host, 'computer::act')).toMatchObject([{ session_id: 'c2', action: 'press', keys: ['tab'] }])
    await host.press('screen-c3')
    await host.tick(100)
    expect(holds().at(-1)).toMatchObject({ session_id: 'c2', seconds: 0 })
    expect(host.prop('main-name', 'text')).toBe('packing-desk')
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
  })

  it('gives the picture all the room there is while it takes its shape, and more without the keys', async () => {
    await desk()
    const tall = () => host.prop('wheel-frame', 'height') as number
    await host.press('wheel')
    await host.tick(500)
    const [before, asked] = [tall(), shaping(host, 'wheel-screen', 700, tall())]
    expect(asked?.payload).toMatchObject({ session_id: 'c2', width: 700, height: before })
    expect(before).toBe(850 - 330)
    await host.press('controls')
    expect(visible(host, 'key-esc') || visible(host, 'text')).toBe(false)
    expect(tall()).toBe(850 - 180)
  })

  it('answers the task without leaving', async () => {
    await desk()
    await host.type('answer-text', 'C-14')
    await host.press('go-on')
    await host.tick(100)
    expect(called(host, 'computer::run')).toHaveLength(1)
    expect(visible(host, 'ask-c1')).toBe(false)
    expect(deck()).toHaveLength(1)
  })

  it('narrower, the list goes under the screen', async () => {
    await desk(acme(), 900)
    expect(visible(host, 'acts') && visible(host, 'ask-c1')).toBe(true)
  })

  it('a link to one computer, or to its wheel, opens it here', async () => {
    await desk(acme(), 1366, 'live', { session: 'c3' })
    expect(host.prop('main-name', 'text')).toBe('packing-desk')
    host.dispose()
    await desk(acme(), 1366, 'wheel', { session: 'c3' })
    expect(host.prop('main-state', 'text')).toMatch(/^You are in control/)
  })

  it('another one that is stuck is a press away', async () => {
    const world = await desk(acme({ sessions: [SANDBOX, DESK] }))
    await host.press('screen-c3')
    expect(read(host, 'stuck-c2')).toContain('The last 3 clicks changed nothing on Sandbox')
    await acts(host, world, act(SANDBOX, NOW + 1000, { action: 'click', x: 5, y: 5 }))
    expect(visible(host, 'stuck-c2')).toBe(false)
  })

  it('none open: how to open the first', async () => {
    await desk(acme({ sessions: [], acts: [] }))
    expect(visible(host, 'choose-sandbox')).toBe(true)
  })
})

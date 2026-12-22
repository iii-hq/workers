/** The opening on a phone (D11 A). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { ACTS, act, at, DESK, NOW, SANDBOX } from './data'
import { acme, acts, app, called, changes, held, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function wall(world: World = acme(), options: Parameters<typeof app>[1] = {}) {
  host = await app(world, options)
  await host.mount('root')
  await host.tick(10)
  return world
}
const deck = () => host.deck.map((c) => [c.name, c.params])

describe('the wall at 14:26:08', () => {
  it('has the one in use on top, a moment old, with the pointer where it was last pressed', async () => {
    await wall()
    expect(read(host).slice(0, 3)).toEqual(['Computer', '3 open, 1 in use', '2 computers need you'])
    expect(host.prop('main-name', 'text')).toBe('Sandbox')
    expect(host.prop('main-state', 'text')).toBe('An agent clicked 8 s ago')
    expect(host.prop('thumb-c2', 'point')).toEqual({ x: 127 / 1280, y: 410 / 800, tone: 'attention' })
    // A page to choose from: no live screen, but a picture now and then.
    expect(host.findAll({ type: 'RemoteScreen' })).toEqual([])
    const looks = () => called(host, 'computer::look').filter((c) => c.session_id === 'c2')
    expect(looks()).toEqual([{ session_id: 'c2', max_age_ms: 2000 }])
    // It keeps the time by itself.
    await host.tick(4000)
    expect(host.prop('main-state', 'text')).toBe('An agent clicked 12 s ago')
    expect(looks()).toHaveLength(3)
  })

  it('asks for no picture while another page lies over it', async () => {
    await wall()
    const looks = () => called(host, 'computer::look').length
    await host.press('did')
    await host.tick(10)
    const before = looks()
    await host.tick(2 * 60_000)
    expect(looks()).toBe(before)
    await host.back()
    await host.tick(10)
    expect(looks()).toBeGreaterThan(before)
  })

  it('goes by the worker’s clock, wherever the phone’s is', async () => {
    await wall(acme({ ahead: 5 * 60_000 }))
    expect(host.prop('main-state', 'text')).toBe('Quiet for 5 min')
  })

  it('says how many need the person, and opens them', async () => {
    await wall()
    expect(host.prop('notice-text', 'text')).toBe('2 computers need you')
    expect(host.prop('others-need', 'text')).toBe('1 needs you')
  })

  it('names the one that is stuck when it is the only one', async () => {
    await wall(acme({ sessions: [SANDBOX, DESK] }))
    expect(host.prop('notice-text', 'text')).toBe('3 clicks on Sandbox changed nothing')
    await host.press('notice')
    expect(deck().at(-1)).toEqual(['live', { session: 'c2' }])
  })

  it('has the others under it, and a press brings one to the top', async () => {
    await wall()
    const row = (id: string) => host.find(`other-${id}`).props ?? {}
    expect(row('c1')).toMatchObject({ title: 'This Mac', subtitle: 'Waits for your answer' })
    expect(row('c3')).toMatchObject({ title: 'packing-desk', subtitle: 'Quiet for 8 min' })
    expect(host.prop('thumb-c3', 'file')).toEqual({
      fn: 'computer::journal::picture',
      payload: { id: 'c3-1-look1' },
    })
    await host.press('other-c3')
    expect(host.prop('main-name', 'text')).toBe('packing-desk')
    expect(row('c2').title).toBe('Sandbox')
  })

  it('tells what they did, the same thing three times as one', async () => {
    await wall()
    const rows = host.findAll({ type: 'ListRow' }).filter((n) => /^(act|asked)-/.test(String(n.props?.testTag)))
    expect(rows.map((n) => [n.props?.title, n.props?.subtitle])).toEqual([
      ['Clicked the same place 3 times', 'Sandbox. Nothing changed'],
      ['Your task stopped to ask', 'This Mac. It needs “Shelf”'],
      ['Typed into “Count”', 'This Mac. The text isn’t shown'],
      ['Typed into “Delivery”', 'This Mac. The text isn’t shown'],
      ['Pressed “Add a line”', 'This Mac. The screen changed'],
      ['Clicked at the bottom right', 'Sandbox. The screen changed'],
    ])
    expect(rows[1]?.props?.time).toBe(at(14, 25, 40))
    expect(rows[0]?.props?.time).toBe(at(14, 26))
    await host.press(String(rows[0]?.props?.testTag))
    expect(deck().at(-1)).toEqual(['did', { computer: 'c2-1', act: ACTS[0].id }])
  })
})

describe('what happens while it is open', () => {
  it('an act that changes something ends the warning', async () => {
    const world = await wall(acme({ sessions: [SANDBOX, DESK] }))
    const moved = act(SANDBOX, NOW + 1000, { action: 'click', x: 600, y: 100 })
    await acts(host, world, { ...moved, settled: false, changed: undefined, after: undefined })
    // Nobody knows yet what came of it.
    expect(visible(host, 'notice')).toBe(true)
    await acts(host, world, moved)
    expect(visible(host, 'notice')).toBe(false)
    expect(host.prop('thumb-c2', 'point')).toMatchObject({ hue: 'blue' })
    expect(called(host, 'computer::journal::list')).toHaveLength(1)
  })

  it('clicks of the person’s own that go nowhere are nobody stuck', async () => {
    const world = await wall(acme({ sessions: [SANDBOX, DESK], acts: [] }))
    const own = (n: number, more = {}) =>
      act(SANDBOX, NOW + n * 1000, { action: 'click', x: 5, y: 5, changed: false, conversation: undefined, ...more })
    for (const n of [1, 2, 3]) await acts(host, world, own(n))
    expect(visible(host, 'notice')).toBe(false)
    // An agent's do count, and the person's between them take nothing away.
    const theirs = { conversation: { id: 'chat-7', name: 'Count shelf C' } }
    for (const n of [4, 5]) await acts(host, world, own(n, theirs))
    await acts(host, world, own(6))
    expect(visible(host, 'notice')).toBe(false)
    await acts(host, world, own(7, theirs))
    expect(host.prop('notice-text', 'text')).toBe('3 clicks on Sandbox changed nothing')
    // Until the person's click does something.
    await acts(host, world, own(8, { changed: true }))
    expect(visible(host, 'notice')).toBe(false)
  })

  it('after a quarter of an hour nobody is trying any more', async () => {
    await wall(acme({ sessions: [SANDBOX, DESK] }))
    await host.tick(14 * 60_000)
    expect(visible(host, 'notice')).toBe(true)
    await host.tick(2 * 60_000)
    expect(visible(host, 'notice')).toBe(false)
  })

  it('somebody takes the wheel, and gives it back', async () => {
    const world = await wall()
    await changes(host, world, 'c2', held(world, 'c2', NOW))
    expect(host.prop('main-state', 'text')).toBe('Something else has the wheel')
    await changes(host, world, 'c2', { hold: undefined })
    expect(host.prop('main-state', 'text')).toMatch(/^An agent clicked/)
  })

  it('a computer that opens or stops is there or gone', async () => {
    const world = await wall()
    world.sessions = [SANDBOX]
    await host.emitObserved('computer::on-session-stopped', { session_id: 'c3' } as never)
    await host.tick(100)
    expect(read(host)).toContain('1 open, 1 in use')
    expect(visible(host, 'others')).toBe(false)
  })
})

describe('the three dots', () => {
  const pick = (label: string) => ({
    actionMenu: (args: unknown) =>
      (args as { actions: { label: string }[] }).actions.findIndex((a) => a.label === label),
  })

  it('stops a sandbox only after saying what goes with it', async () => {
    let asked = ''
    const world = await wall(acme(), {
      ui: {
        ...pick('Stop'),
        confirm: (args: unknown) => {
          asked = String((args as { message: string }).message)
          return true
        },
      },
    })
    await host.press('more')
    expect(host.menus.at(-1)).toMatchObject({ title: 'Sandbox', subtitle: 'Linux, 1280 × 800' })
    expect(asked).toMatch(/^Everything on it goes away/)
    expect(called(host, 'computer::sessions::stop')).toEqual([{ session_id: 'c2' }])
    expect(world.sessions).toHaveLength(2)
  })

  it('renames, and shares the picture as it is now', async () => {
    await wall(acme(), { ui: { ...pick('Rename'), prompt: () => 'Portal' } })
    await host.press('more')
    await host.tick(100)
    expect(host.prop('main-name', 'text')).toBe('Portal')
    host.dispose()
    await wall(acme(), { ui: pick('Share the picture') })
    await host.press('more')
    expect(host.shared.at(-1)).toMatchObject({ filename: 'sandbox.jpg', mime: 'image/jpeg' })
  })
})

describe('when there is nothing to show', () => {
  it('no computer: how to open the first one', async () => {
    await wall(acme({ sessions: [], acts: [] }))
    expect(read(host)).toEqual(
      expect.arrayContaining(['None is open yet', 'This Mac', 'A sandbox', 'Another computer']),
    )
    await host.press('open')
    await host.tick(100)
    expect(called(host, 'computer::sessions::start')).toEqual([{ image: 'desktop' }])
    expect(host.prop('main-name', 'text')).toBe('Sandbox')
  })

  it('nothing done yet, a screen that can’t be shown, and a worker that doesn’t answer', async () => {
    const blind = { ...SANDBOX, endpoint: 'native', coordinates: { supported: false, reason: 'A Wayland desktop' } }
    await wall(acme({ sessions: [blind], acts: [] }))
    expect(host.prop('blind', 'text')).toBe('A Wayland desktop')
    expect(visible(host, 'live')).toBe(false)
    expect(visible(host, 'quiet')).toBe(true)
    expect(called(host, 'computer::look')).toEqual([])
    host.dispose()

    const world = acme()
    world.broken['computer::sessions::list'] = new HostError('timeout', 'no answer')
    await wall(world)
    expect(read(host, 'error')).toEqual(
      expect.arrayContaining(['Couldn’t read the computers', 'It didn’t answer in time.']),
    )
    world.broken = {}
    await host.press('retry')
    await host.tick(10)
    expect(host.prop('main-name', 'text')).toBe('Sandbox')
  })
})

/** A press is for what the person had in front of them, once, and what is shown after it is from after it. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { act, DESK, MAC, NOW, SANDBOX } from './data'
import { acme, acts, app, called, changes, gate, read, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

const WIDE = { env: { width: 1366, height: 900, windowClass: 'wide' as const } }
async function open(name: string, params = {}, world: World = acme(), options = {}): Promise<World> {
  host = await app(world, options)
  await host.mount(name, params)
  // As long as a person needs to go for a button that has just appeared.
  await host.tick(500)
  return world
}
const holds = () => called(host, 'computer::sessions::hold')
const others = () =>
  host
    .findAll({ type: 'ListRow' })
    .map((n) => String(n.props?.testTag))
    .filter((tag) => tag.startsWith('other-'))
/** A button that is at it takes no second press. */
const taken = (tag: string) => expect(host.press(tag)).rejects.toThrow('not enabled')
const deck = () => host.deck.map((c) => [c.name, c.params])
const click = (s: typeof SANDBOX, at: number) => act(s, at, { action: 'click', x: 640, y: 400 })

describe('what was in front', () => {
  it('a tap on the screen says which picture it was made on', async () => {
    await open('wheel', { session: 'c2' })
    const { input } = host.prop('wheel-screen', 'wire') as { input: { tap: object } }
    expect(input.tap).toMatchObject({ action: 'click', x: '$x', y: '$y', seen_frame: '$seq' })
  })

  it('nothing on the wall changes places while it is looked at', async () => {
    const world = await open('root')
    expect([host.prop('main-name', 'text'), others()]).toEqual(['Sandbox', ['other-c1', 'other-c3']])
    // Somebody works on the last one, then on the one before it, and a new one opens.
    await acts(host, world, click(DESK, NOW + 1000))
    await acts(host, world, click(MAC, NOW + 2000))
    world.sessions = [...world.sessions, { ...DESK, session_id: 'c4', computer: 'c4-1', created_ms: NOW + 3000 }]
    await host.emitObserved('computer::on-session-started', { session_id: 'c4' })
    await host.tick(500)
    expect(host.prop('main-name', 'text')).toBe('Sandbox')
    expect(others()).toEqual(['other-c1', 'other-c3', 'other-c4'])
    await host.press('wheel')
    expect(deck().at(-1)).toEqual(['wheel', { session: 'c2' }])
    // Coming back is a new look: what was last used is on top. The person clicked nothing on theirs.
    await host.back()
    await host.tick(500)
    expect(host.prop('main-name', 'text')).toBe('packing-desk 2')
  })

  it('the one on top closed: the next one takes its place, and nobody has its wheel', async () => {
    const world = await open('root', {}, acme(), WIDE)
    await host.press('wheel')
    await host.tick(100)
    expect(holds().at(-1)).toMatchObject({ session_id: 'c2', seconds: 30 })
    world.sessions = world.sessions.filter((s) => s.session_id !== 'c2')
    await host.emitObserved('computer::on-session-stopped', { session_id: 'c2' })
    await host.tick(11_000)
    expect(host.prop('main-name', 'text')).not.toBe('Sandbox')
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
    expect(holds().every((h) => h.session_id === 'c2')).toBe(true)
  })

  it('looking at another one while driving takes nothing from anybody', async () => {
    const world = await open('live', { session: 'c3' }, acme({ sessions: [SANDBOX, DESK] }), WIDE)
    await host.press('wheel')
    await host.tick(100)
    await host.press('stuck-c2')
    await host.tick(500)
    expect(host.prop('main-name', 'text')).toBe('Sandbox')
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
    expect(holds().every((h) => h.session_id === 'c3')).toBe(true)
    expect(world.sessions.some((s) => s.hold)).toBe(false)
  })

  it('on Home the one in use takes the place, and a press as it comes is for the one before', async () => {
    const world = acme()
    host = await app(world)
    await host.mountWidget('one', {}, { size: 'L', w: 326, h: 300 })
    await host.tick(1000)
    expect(host.find('one').props?.title).toBe('Sandbox')
    await acts(host, world, click(DESK, NOW + 2000))
    expect(host.find('one').props?.title).toBe('packing-desk')
    await host.press('wheel')
    expect(deck().at(-1)).toEqual(['wheel', { session: 'c2' }])
  })

  it('what is written stays when the computers are read again', async () => {
    const world = await open('now')
    await host.type('answer-text', 'C-1')
    await changes(host, world, 'c1', { name: 'The Mac' }, 'name')
    expect(read(host, 'ask-c1').join(' ')).toContain('The Mac')
    expect(host.prop('answer-text', 'value')).toBe('C-1')
  })
})

describe('once', () => {
  it('an answer: until the run that is shown is another one', async () => {
    const world = await open('task', { session: 'c1' })
    const { wait, open: go } = gate()
    world.slow = { 'computer::run::status': wait }
    await host.type('answer-text', 'C-14')
    await host.press('go-on')
    await host.tick(200)
    // The worker has it; the page still shows the question.
    await taken('go-on')
    await host.type('answer-text', 'C-15')
    await host.submit('answer-text')
    await host.tick(200)
    expect(called(host, 'computer::run')).toHaveLength(1)
    go()
    await host.tick(200)
    expect(visible(host, 'question')).toBe(false)
  })

  it('the end of a run: that one, until it ended', async () => {
    const world = await open('task', { session: 'c1' })
    const { wait, open: go } = gate()
    world.slow = { 'computer::run::status': wait }
    await host.press('end')
    await host.tick(200)
    await taken('end')
    expect(called(host, 'computer::run::stop')).toEqual([{ session_id: 'c1', run: 'run-1' }])
    go()
    await host.tick(200)
    expect(visible(host, 'question')).toBe(false)
  })

  it('giving the wheel back, and stopping a computer', async () => {
    const world = await open('wheel', { session: 'c2' })
    await host.tick(200)
    const { wait, open: go } = gate()
    world.slow = { 'computer::sessions::list': wait }
    const before = holds().length
    await host.press('give-back')
    await taken('give-back')
    await host.tick(200)
    await taken('give-back')
    go()
    await host.tick(200)
    expect(holds().slice(before)).toMatchObject([{ session_id: 'c2', seconds: 0 }])
    host.dispose()

    const more = await open('live', { session: 'c2' }, acme(), { ui: { confirm: () => true } })
    const slow = gate()
    more.slow = { 'computer::sessions::list': slow.wait }
    await host.press('stop')
    await host.tick(200)
    await taken('stop')
    slow.open()
    await host.tick(200)
    expect(called(host, 'computer::sessions::stop')).toHaveLength(1)
  })

  it('a second tap is not for the button that came under it', async () => {
    // Start: "End it here" comes to its place, and is for whoever sees it.
    await open('task', { session: 'c1' }, acme({ sessions: [MAC], tasks: {} }))
    await host.type('app', 'Tally')
    await host.submit('app')
    await host.type('goal', 'delivery 4418 is on the stock sheet')
    await host.press('start')
    await host.tick(120)
    await host.press('end')
    await host.tick(500)
    expect(called(host, 'computer::run::stop')).toEqual([])
    await host.press('end')
    await host.tick(100)
    expect(called(host, 'computer::run::stop')).toHaveLength(1)
    host.dispose()

    // Take the wheel, on a wide window: "Give it back" does.
    await open('live', { session: 'c2' }, acme(), WIDE)
    await host.press('wheel')
    await host.tick(120)
    await host.press('give-back')
    await host.tick(500)
    expect(host.prop('main-state', 'text')).toMatch(/^You are in control/)
    expect(holds().every((h) => h.seconds === 30)).toBe(true)
    // Nor is it a click on the screen: that takes them a moment later.
    await host.press('give-back')
    await host.tick(120)
    await host.press('wheel')
    await host.tick(500)
    expect(host.prop('main-state', 'text')).not.toMatch(/control/)
    host.dispose()

    // On a phone each is a page of its own.
    await open('live', { session: 'c2' })
    await host.press('wheel')
    await host.tick(200)
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
    await host.press('give-back')
    await host.tick(500)
    expect(deck().at(-1)).toEqual(['wheel', { session: 'c2' }])
    expect(host.prop('wheel-screen', 'mode')).toBe('interact')
    await host.press('give-back')
    await host.tick(100)
    expect(deck().at(-1)).toEqual(['live', { session: 'c2' }])
    await host.press('wheel')
    await host.press('stop')
    await host.tick(100)
    expect(deck().at(-1)).toEqual(['live', { session: 'c2' }])
    expect(called(host, 'computer::sessions::stop')).toEqual([])
  })

  it('a page, however quick the second tap was', async () => {
    host = await app(acme())
    await host.mountWidget('one', {}, { size: 'L', w: 326, h: 300 })
    await host.tick(1000)
    await host.press('larger')
    await host.press('larger')
    expect(deck().filter(([page]) => page === 'live')).toHaveLength(1)
  })
})

describe('what was read before a change', () => {
  it('is not new, however late it comes', async () => {
    const world = await open('wheel', { session: 'c2' }, acme(), WIDE)
    await host.tick(200)
    expect(host.prop('main-state', 'text')).toMatch(/^You are in control/)
    // A reading that has the hold in it is on its way as the wheel is given back.
    const { wait, open: go } = gate()
    world.slow = { 'computer::sessions::list': wait }
    await host.emitObserved('computer::on-session-changed', { session_id: 'c1', what: 'name' })
    await host.tick(100)
    world.slow = {}
    await host.press('give-back')
    await host.tick(200)
    go()
    await host.tick(200)
    expect(host.prop('main-state', 'text')).not.toMatch(/control/)
    expect(host.prop('wheel', 'text')).toBe('Take control')
    host.dispose()
    // And one that was asked for first and comes last changes nothing back.
    const other = await open('root')
    const late = gate()
    other.slow = { 'computer::sessions::list': late.wait }
    await host.emitObserved('computer::on-session-changed', { session_id: 'c2', what: 'name' })
    await host.tick(100)
    other.slow = {}
    await changes(host, other, 'c2', { name: 'Counting' }, 'name')
    expect(host.prop('main-name', 'text')).toBe('Counting')
    late.open()
    await host.tick(200)
    expect(host.prop('main-name', 'text')).toBe('Counting')
  })

  it('a list that was forgotten doesn’t come back', async () => {
    const world = await open('did', {}, acme(), { ui: { confirm: () => true } })
    const { wait, open: go } = gate()
    world.slow = { 'computer::journal::list': wait }
    await host.emitObserved('computer::on-session-started', { session_id: 'c3' })
    await host.tick(100)
    world.slow = {}
    expect(read(host).join(' ')).toMatch(/Clicked/)
    await host.press('forget')
    await host.tick(200)
    go()
    await host.tick(200)
    // Nor what is told meanwhile: it is not remembered.
    await host.emitObserved('computer::on-acted', click(SANDBOX, NOW + 1000) as never)
    await host.tick(100)
    expect(visible(host, 'remember')).toBe(true)
    expect(read(host).join(' ')).not.toMatch(/Clicked/)
  })
})

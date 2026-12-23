/** At the wheel, upright (D13) and sideways (D14). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { act, NOW, SANDBOX } from './data'
import { acme, acts, app, called, changes, finger, gate, held, read, shaping, visible, type World } from './fake'

let host: TestHost
afterEach(() => {
  const { exceptions, violations } = host
  host.dispose()
  expect([exceptions, violations]).toEqual([[], []])
})

async function open(page: string, params: Record<string, unknown>, world = acme(), options = {}): Promise<World> {
  host = await app(world, options)
  await host.mount(page, params as never)
  // As long as a person needs to go for a button that has just appeared.
  await host.tick(500)
  return world
}
/** The sandbox, whose wheel something else has had for two minutes, and goes on with. */
const theirs = (): World => {
  const world = acme()
  world.sessions = [{ ...SANDBOX, ...held(world, 'c2', NOW - 120_000, 'another phone', 600) }]
  return world
}
const holds = () => called(host, 'computer::sessions::hold')
const did = () => called(host, 'computer::act')

describe('at the wheel', () => {
  it('takes it when the page opens, and goes on with it long before it ends', async () => {
    await open('wheel', { session: 'c2' })
    const mine = { session_id: 'c2', seconds: 30, holder: expect.stringMatching(/^app-.{16,}/) }
    expect(holds()).toEqual([mine])
    expect(read(host).slice(0, 2)).toEqual(['You are in control', 'Sandbox, 0:00'])
    expect(host.prop('wheel-screen', 'mode')).toBe('interact')
    await host.tick(10_000)
    expect(holds()).toEqual([mine, { ...mine, renew: true }])
    expect(read(host)[1]).toBe('Sandbox, 0:10')
    await host.tick(60_000)
    expect(read(host)[1]).toBe('Sandbox, 1:10')
  })

  it('says with everything it does that the wheel is its own, and nothing else is taken', async () => {
    const world = await open('wheel', { session: 'c2' })
    const at = { session: 'c2', x: 12, y: 34, seq: 1_766_000_000_123, dx: 0, dy: 40, text: 'a', key: 'enter' }
    const word = holds()[0].holder
    for (const does of ['tap', 'scroll', 'type', 'key']) {
      const { fn, payload } = finger(host, 'wheel-screen', does, at)
      expect([fn, payload.holder]).toEqual(['computer::act', word])
      expect(world.ask?.(fn, payload)).toMatchObject({ ok: true })
      expect(() => world.ask?.(fn, { ...payload, holder: undefined })).toThrow(/has the wheel/)
    }
    // A place is one of the picture that was on the glass.
    for (const does of ['tap', 'scroll']) {
      expect(finger(host, 'wheel-screen', does, at).payload.seen_frame).toBe(at.seq)
    }
    await host.press('key-esc')
    await host.press('chord-copy')
    // What pauses a film, which takes no tap.
    await host.press('key-space')
    expect(did().map((c) => c.holder)).toEqual([word, word, word])
    expect(did().at(-1)).toMatchObject({ action: 'press', keys: ['space'] })
  })

  it('another computer under the same number gets a screen of its own', async () => {
    const world = await open('wheel', { session: 'c2' })
    const screen = () => host.find('wheel-screen').id
    const first = screen()
    await host.tick(10_000)
    expect(screen()).toBe(first)
    await changes(host, world, 'c2', { computer: 'c2-9', hold: undefined })
    expect(screen()).not.toBe(first)
  })

  it('says who can still watch before anything is typed', async () => {
    await open('wheel', { session: 'c2' })
    // Whole, under the field: a phone's header has no room for half of it.
    const both = 'No agent of a chat can click or look. A program on the computer that runs iii can still watch.'
    expect(host.prop('watched', 'text')).toBe(both)
    host.dispose()
    await open('sideways', { session: 'c2' }, acme(), { env: { width: 844, height: 390 } })
    await host.press('keyboard')
    expect(visible(host, 'watched')).toBe(true)
    expect(host.prop('watched', 'text')).toBe(both)
  })

  it('a renewal that is answered "not yours" loses it, whatever else is known', async () => {
    const world = acme()
    const { wait, open: answered } = gate()
    world.slow = { 'computer::sessions::hold': wait }
    await open('wheel', { session: 'c2' }, world)
    // It is given, and since then nobody says whose it is.
    world.broken['computer::sessions::list'] = new HostError('timeout', 'no answer')
    world.slow = {}
    answered()
    await host.tick(100)
    expect(visible(host, 'lost')).toBe(false)
    world.sessions = [{ ...SANDBOX, ...held(world, 'c2', NOW + 1_000, 'another phone', 600) }]
    await host.tick(10_000)
    expect(holds().at(-1)).toMatchObject({ renew: true })
    expect(visible(host, 'lost')).toBe(true)
    const asked = holds().length
    await host.tick(30_000)
    expect(holds()).toHaveLength(asked)
  })

  it('closing the computer gives the wheel back first', async () => {
    let more: string[] = []
    const ui = {
      actionMenu: (args: unknown) => {
        more = (args as { actions: { label: string }[] }).actions.map((a) => a.label)
        return more.indexOf('Stop')
      },
      confirm: () => true,
    }
    await open('wheel', { session: 'c2' }, acme(), { ui })
    await host.press('more')
    await host.tick(100)
    const asked = host.requests.filter((r) => r.method === 'call').map((r) => r.args)
    const at = (fn: string, seconds?: number) =>
      asked.findIndex((a) => a.fn === fn && (a.payload as { seconds?: number }).seconds === seconds)
    expect(more).toContain('Stop')
    expect(at('computer::sessions::hold', 0)).toBeGreaterThan(0)
    expect(at('computer::sessions::stop')).toBeGreaterThan(at('computer::sessions::hold', 0))
  })

  it('shows where it was last pressed, on the picture', async () => {
    await open('wheel', { session: 'c2' })
    expect(host.prop('wheel-screen', 'point')).toMatchObject({ x: 127 / 1280, y: 410 / 800 })
  })

  it('a click that was not made says why', async () => {
    const world = await open('wheel', { session: 'c2' })
    world.left = 'The screen changed, nothing was clicked'
    const { fn, payload } = finger(host, 'wheel-screen', 'tap', { session: 'c2', x: 1, y: 1, seq: 5 })
    let message = ''
    try {
      world.ask?.(fn, payload)
    } catch (e) {
      message = (e as Error).message
    }
    await host.emit('wheel-screen', 'error', [message])
    expect(host.toasts.at(-1)).toEqual({ text: world.left, kind: 'error' })
  })

  it('an app that is not on screen lets it go, and takes nothing when it comes back', async () => {
    const world = await open('wheel', { session: 'c2' })
    const asked = holds().length
    await host.env({ visible: false })
    await host.tick(60_000)
    expect(holds()).toHaveLength(asked)
    await host.env({ visible: true })
    await host.tick(500)
    expect(host.prop('lost-text', 'text')).toBe('Nobody is in control now')
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
    await host.tick(30_000)
    expect(world.sessions.find((s) => s.session_id === 'c2')?.hold).toMatchObject({ since_ms: NOW })
    await host.press('take-again')
    await host.tick(500)
    expect(read(host)[0]).toBe('You are in control')
  })

  it('a phone that comes back finds who took it meanwhile, and leaves it to them', async () => {
    const world = await open('wheel', { session: 'c2' })
    await host.env({ online: false })
    await host.tick(45_000)
    world.sessions = world.sessions.map((s) =>
      s.session_id === 'c2' ? { ...s, ...held(world, 'c2', NOW + 40_000, 'another phone', 600) } : s,
    )
    await host.env({ online: true })
    await host.tick(25_000)
    expect(host.prop('lost-text', 'text')).toBe('Something else took control')
    expect(world.words?.c2).toBe('another phone')
  })

  it('a page that opens without a connection reads whose it is before it takes it', async () => {
    const world = acme()
    host = await app(world)
    await host.mount('root')
    await host.tick(10)
    world.broken['computer::sessions::hold'] = new HostError('timeout', 'no answer')
    await host.press('wheel')
    await host.tick(200)
    expect(holds()).toHaveLength(1)
    world.sessions = world.sessions.map((s) =>
      s.session_id === 'c2' ? { ...s, ...held(world, 'c2', NOW + 200, 'another phone', 600) } : s,
    )
    world.broken = {}
    await host.tick(10_000)
    expect(host.prop('lost-text', 'text')).toBe('Something else took control')
    expect(world.words?.c2).toBe('another phone')
  })

  it('the word is kept on the device: an app that is opened again still has its own wheel', async () => {
    const world = await open('wheel', { session: 'c2' })
    const word = holds()[0].holder
    expect(host.storage.get('holder')).toBe(word)
    const storage = Object.fromEntries(host.storage)
    // It was closed at the wheel, and gave nothing back.
    const { sessions, words } = world
    host.dispose()
    await open('wheel', { session: 'c2' }, acme({ sessions, words }), { storage })
    expect(read(host)[0]).toBe('You are in control')
    expect(holds().map((h) => h.holder)).toEqual([word])
  })

  it('counts by the worker’s clock, wherever the phone’s is', async () => {
    for (const ahead of [-5 * 60_000, 5 * 60_000]) {
      await open('wheel', { session: 'c2' }, acme({ ahead }))
      expect(read(host)[1]).toBe('Sandbox, 0:00')
      await host.tick(10_000)
      expect(read(host)[1]).toBe('Sandbox, 0:10')
      host.dispose()
    }
  })

  it('one renewal nobody answered loses nothing: the next one goes on with it', async () => {
    const world = await open('wheel', { session: 'c2' })
    world.broken['computer::sessions::hold'] = new HostError('timeout', 'no answer')
    await host.tick(10_000)
    expect(holds()).toHaveLength(2)
    expect(read(host)[0]).toBe('You are in control')
    expect(host.prop('wheel-screen', 'mode')).toBe('interact')
    expect(host.toasts).toEqual([])
    world.broken = {}
    await host.tick(30_000)
    expect(holds().at(-1)).toMatchObject({ renew: true })
    expect(read(host)[0]).toBe('You are in control')
  })

  it('what goes wrong again and again is said once in five seconds', async () => {
    await open('wheel', { session: 'c2' })
    const fails = () => host.emit('wheel-screen', 'error', ['The connection was lost'])
    await fails()
    await host.tick(1_000)
    await fails()
    expect(host.toasts).toHaveLength(1)
    await host.tick(4_500)
    await fails()
    expect(host.toasts).toHaveLength(2)
  })

  it('a page under another one doesn’t ask for it too', async () => {
    await open('wheel', { session: 'c2' })
    await host.press('sideways')
    await host.tick(100)
    const asked = holds().length
    await host.tick(30_000)
    expect(holds()).toHaveLength(asked + 3)
  })

  it('what is being written stays through news of the computer, and the last press leaves with the shape it was in', async () => {
    const world = await open('wheel', { session: 'c2' })
    await host.type('text', 'half a wo')
    expect(host.prop('wheel-screen', 'point')).toMatchObject({ x: 127 / 1280 })
    // It takes the shape of the phone: the same computer, with other news.
    await changes(host, world, 'c2', { screen: { width: 816, height: 784 } }, 'screen')
    expect(host.prop('text', 'value')).toBe('half a wo')
    expect(host.prop('wheel-screen', 'point')).toBeFalsy()
    await changes(host, world, 'c2', { screen: { width: 1280, height: 800 } }, 'screen')
    expect(host.prop('wheel-screen', 'point')).toMatchObject({ x: 127 / 1280 })
  })

  it('says where what is typed can be read on the way', async () => {
    await open('wheel', { session: 'c3' })
    expect(host.prop('readable', 'text')).toMatch(/isn’t encrypted/)
    for (const [endpoint, warns] of [
      ['wss://packing-desk.acme.internal', false],
      ['ws://127.0.0.1:8000', false],
      ['localhost:8000', false],
      ['packing-desk.acme.internal:8000', true],
      ['http://10.0.0.5:8000/ws', true],
      ['ws://localhost.acme.internal:8000', true],
    ] as const) {
      host.dispose()
      const world = acme()
      world.sessions = world.sessions.map((s) => (s.session_id === 'c3' ? { ...s, endpoint } : s))
      await open('wheel', { session: 'c3' }, world)
      expect([endpoint, visible(host, 'readable')]).toEqual([endpoint, warns])
    }
    host.dispose()
    await open('wheel', { session: 'c2' })
    expect(visible(host, 'readable')).toBe(false)
  })

  it('gives it back, and only its own', async () => {
    await open('wheel', { session: 'c2' })
    await host.press('give-back')
    await host.tick(100)
    expect(holds().at(-1)).toMatchObject({ seconds: 0, holder: holds()[0].holder })
  })

  it('whoever goes back leaves it too, and only the screen over it doesn’t', async () => {
    const world = acme()
    host = await app(world)
    await host.mount('root')
    await host.tick(10)
    await host.press('wheel')
    await host.tick(200)
    await host.press('sideways')
    await host.tick(200)
    await host.press('leave')
    await host.tick(200)
    expect(holds().every((h) => h.seconds === 30)).toBe(true)
    await host.back()
    await host.tick(200)
    expect(holds().at(-1)).toMatchObject({ seconds: 0 })
    expect(world.sessions[1].hold).toBeUndefined()
  })

  it('the picture stays where the person put it, whatever they click', async () => {
    const world = await open('wheel', { session: 'c2' })
    await host.press('near')
    const before = host.prop('wheel-screen', 'region')
    expect(before).toBeDefined()
    await acts(host, world, act(SANDBOX, NOW + 300, { action: 'click', x: 1200, y: 40, conversation: undefined }))
    await host.tick(500)
    expect(host.prop('wheel-screen', 'region')).toEqual(before)
  })

  it('presses keys and two at once as that computer has them', async () => {
    await open('wheel', { session: 'c2' })
    await host.press('key-del')
    await host.press('key-up')
    await host.press('chord-copy')
    expect(did().map((c) => c.keys)).toEqual([['backspace'], ['up'], ['ctrl', 'c']])
    host.dispose()
    await open('wheel', { session: 'c1' })
    await host.press('chord-copy')
    expect(did().map((c) => c.keys)).toEqual([['cmd', 'c']])
  })

  it('what is typed is hidden from the start, goes there once, and stays nowhere', async () => {
    await open('wheel', { session: 'c2' })
    expect(host.prop('text', 'keyboard')).toBe('password')
    expect(host.prop('type', 'enabled')).toBe(false)
    await host.type('text', 'correct horse')
    await host.press('type')
    await host.tick(10)
    expect(did()).toEqual([{ session_id: 'c2', holder: holds()[0].holder, action: 'type', text: 'correct horse' }])
    expect(host.prop('text', 'value') ?? '').toBe('')
    // Not in the device's storage, nor in any other call.
    const others = host.requests.filter((r) => r.args.fn !== 'computer::act' && r.args.functionId !== 'computer::act')
    expect(JSON.stringify(others)).not.toContain('correct horse')
    await host.press('hide')
    expect(host.prop('text', 'keyboard') ?? 'text').toBe('text')
  })

  it('what was written for one computer is not typed on the one that came in its place', async () => {
    const world = await open('wheel', { session: 'c2' })
    await host.type('text', 'for the sandbox')
    // The session's name came back for another computer.
    await changes(host, world, 'c2', { computer: 'c2-9' }, 'name')
    expect(host.prop('text', 'value')).toBe('')
  })

  it('without a connection it doesn’t say that no agent can click', async () => {
    await open('wheel', { session: 'c2' })
    await host.env({ online: false })
    expect(read(host)[1]).toBe('Sandbox, 0:00. Not connected')
  })

  it('says it when it didn’t land, and keeps what was written', async () => {
    const world = await open('wheel', { session: 'c2' })
    world.broken['computer::act'] = new HostError('handler_error', 'the computer server closed the connection')
    await host.type('text', '4418')
    await host.press('type')
    await host.tick(10)
    expect(host.prop('text', 'value')).toBe('4418')
    expect(host.toasts.at(-1)).toEqual({ text: 'the computer server closed the connection', kind: 'error' })
  })
})

describe('a computer that takes the shape of the phone', () => {
  const size = (world: World) => world.sessions.find((s) => s.session_id === 'c2')?.screen
  const OWN = { width: 1280, height: 800 }

  it('only once it is driven, and as the one who drives it', async () => {
    const world = acme()
    const { wait, open: answered } = gate()
    world.slow = { 'computer::sessions::hold': wait }
    await open('wheel', { session: 'c2' }, world)
    expect(shaping(host, 'wheel-screen', 386, 460)).toBeNull()
    answered()
    await host.tick(500)
    const asked = shaping(host, 'wheel-screen', 386, 460)
    expect(asked).toEqual({
      fn: 'computer::resize',
      payload: { session_id: 'c2', holder: holds()[0].holder, width: 386, height: 460 },
    })
    world.ask?.('computer::resize', asked?.payload ?? {})
    expect(size(world)).toEqual({ width: 784, height: 936 })
    // It fills the phone: all of it is in view from the start.
    expect(host.prop('near', 'text')).toBe('Larger')
  })

  it('one that keeps its size is asked for none', async () => {
    await open('wheel', { session: 'c3' })
    expect(shaping(host, 'wheel-screen', 386, 460)).toBeNull()
  })

  it('a keyboard on the phone is no other shape', async () => {
    await open('wheel', { session: 'c2' })
    const asks = () => shaping(host, 'wheel-screen', 386, 120) !== null
    await host.emit('text', 'focus', [true])
    expect(asks()).toBe(false)
    await host.emit('text', 'focus', [false])
    await host.tick(100)
    expect(asks()).toBe(false)
    await host.tick(600)
    expect(asks()).toBe(true)
  })

  it('a person who wants its own shape gets it, now and the next time', async () => {
    let checked: unknown
    const ui = {
      actionMenu: (args: unknown) => {
        const { actions } = args as { actions: { label: string; checked?: boolean }[] }
        const at = actions.findIndex((a) => a.label === 'Fit it to this screen')
        checked = actions[at]?.checked
        return at
      },
    }
    const world = await open('wheel', { session: 'c2' }, acme(), { ui })
    world.ask?.('computer::resize', shaping(host, 'wheel-screen', 386, 460)?.payload ?? {})
    await host.press('more')
    await host.tick(100)
    expect([checked, size(world), shaping(host, 'wheel-screen', 386, 460)]).toEqual([true, OWN, null])
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    await open('wheel', { session: 'c2' }, acme(), { storage, ui })
    expect(shaping(host, 'wheel-screen', 386, 460)).toBeNull()
    await host.press('more')
    await host.tick(100)
    expect(checked).toBe(false)
    expect(shaping(host, 'wheel-screen', 386, 460)).not.toBeNull()
  })
})

describe('a phone that is turned, and one that folds', () => {
  // As the host says it: 720 points across are a wide window, however low.
  const LYING = { width: 874, height: 382, windowClass: 'wide' as const }
  const UPRIGHT = { width: 402, height: 780, windowClass: 'compact' as const }
  const OPENED = { width: 879, height: 617, windowClass: 'wide' as const }
  const gaveBack = () => holds().some((h) => h.seconds === 0)

  it('has the keys at the sides at once, and stays in control', async () => {
    await open('wheel', { session: 'c2' })
    await host.env(LYING)
    await host.tick(500)
    expect(host.deck).toHaveLength(1)
    expect(host.prop('leave', 'label')).toBe('Back')
    expect(host.prop('wheel-screen', 'mode')).toBe('interact')
    expect(shaping(host, 'wheel-screen', 610, 382)).not.toBeNull()
    await host.env(UPRIGHT)
    await host.tick(40_000)
    expect(read(host)[0]).toBe('You are in control')
    expect(gaveBack()).toBe(false)
  })

  it('lying, it is no wide window', async () => {
    await open('root', {}, acme(), { env: LYING })
    expect(visible(host, 'screens')).toBe(false)
  })

  it('a keyboard on it changes no layout', async () => {
    await open('wheel', { session: 'c2' }, acme(), { env: OPENED })
    await host.press('controls')
    const field = host.find('text').id
    await host.env({ height: 300 })
    await host.tick(500)
    expect(host.find('text').id).toBe(field)
    expect(visible(host, 'main-name')).toBe(true)
  })

  it('opened while it drives, it goes on wide; closed, on the page for a phone', async () => {
    await open('wheel', { session: 'c2' })
    await host.env(OPENED)
    await host.tick(500)
    expect(host.prop('main-state', 'text')).toMatch(/^You are in control/)
    await host.env(UPRIGHT)
    await host.tick(500)
    expect(read(host)[0]).toBe('You are in control')
    host.dispose()

    await open('root', {}, acme(), { env: OPENED })
    await host.press('wheel')
    await host.tick(500)
    await host.env(UPRIGHT)
    await host.tick(5_000)
    expect(host.deck.at(-1)?.name).toBe('wheel')
    expect(read(host)[0]).toBe('You are in control')
    expect(gaveBack()).toBe(false)
    // And whoever goes back from there gives it back, as always.
    await host.back()
    await host.tick(200)
    expect(gaveBack()).toBe(true)
  })
})

describe('the keys', () => {
  const shown = () => host.findAll('keys').length > 0 && visible(host, 'key-esc')

  it('go away for the picture, and stay away the next time', async () => {
    await open('wheel', { session: 'c2' })
    expect(shown() && visible(host, 'text')).toBe(true)
    await host.press('controls')
    expect(shown() || visible(host, 'text') || visible(host, 'how')).toBe(false)
    expect(visible(host, 'give-back')).toBe(true)
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    for (const env of [undefined, { width: 844, height: 390 }]) {
      await open('sideways', { session: 'c2' }, acme(), { storage, ...(env ? { env } : {}) })
      expect(visible(host, 'key-esc')).toBe(false)
      expect(visible(host, 'leave') && visible(host, 'controls')).toBe(true)
      // Its word has no room there: its icon does, and a screen reader says it.
      expect(visible(host, 'give-back')).toBe(true)
      expect(host.prop('give-back', 'a11yLabel')).toBe('Give it back')
      await host.press('controls')
      expect(visible(host, 'key-esc') && visible(host, 'give-back')).toBe(true)
      host.dispose()
    }
    await open('wheel', { session: 'c2' }, acme(), { storage })
    expect(shown()).toBe(false)
  })

  it('share the line where their words stay whole, and are pushed along it on a narrow phone', async () => {
    for (const [width, type] of [
      [402, 'Row'],
      [390, 'Row'],
      [375, 'Scroll'],
      [360, 'Scroll'],
    ] as const) {
      await open('wheel', { session: 'c2' }, acme(), { env: { width, height: 800 } })
      expect([width, host.find('keys').type]).toEqual([width, type])
      host.dispose()
    }
    await open('wheel', { session: 'c2' })
  })

  it('kept as nothing that is a key are the first ones again', async () => {
    await open('wheel', { session: 'c2' }, acme(), { storage: { keys: ['ctrl shift', 7] } })
    expect(visible(host, 'key-esc')).toBe(true)
  })

  it('start away on a short screen, until the person wants them', async () => {
    const env = { width: 466, height: 556 }
    await open('wheel', { session: 'c2' }, acme(), { env })
    expect(shown()).toBe(false)
    await host.press('controls')
    expect(shown()).toBe(true)
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    await open('wheel', { session: 'c2' }, acme(), { env, storage })
    expect(shown()).toBe(true)
  })

  it('who has it now is said also while they are away', async () => {
    const world = await open('wheel', { session: 'c2' })
    await host.press('controls')
    await changes(host, world, 'c2', held(world, 'c2', NOW + 200, 'another phone', 600))
    expect(visible(host, 'lost') && visible(host, 'how')).toBe(true)
  })

  it('are the person’s: taken away, added, put in order, and kept', async () => {
    await open('wheel', { session: 'c2' })
    await host.press('keys-edit')
    await host.tick(100)
    expect(host.deck.at(-1)?.name).toBe('keys')
    const chords = () => host.keys('my-keys')
    expect(chords().slice(0, 4)).toEqual(['esc', 'tab', 'enter', 'backspace'])
    await host.itemPress('my-keys', 'tab', 'key-remove')
    await host.type('chord', 'Ctrl + Shift + T')
    await host.press('chord-add')
    await host.type('chord', 'what is this')
    await host.press('chord-add')
    expect(host.toasts.at(-1)?.text).toBe('Write it like ctrl+shift+t')
    expect(chords()).not.toContain('tab')
    expect(chords().at(-1)).toBe('ctrl+shift+t')
    await host.emit('my-keys', 'drop', ['ctrl+shift+t', 0, host.find('my-keys').id])
    expect(chords()[0]).toBe('ctrl+shift+t')
    // Whoever chooses them goes on driving.
    await host.tick(40_000)
    await host.back()
    await host.tick(500)
    expect(visible(host, 'lost')).toBe(false)
    expect(visible(host, 'key-tab')).toBe(false)
    await host.press('chord-ctrl+shift+t')
    expect(did().at(-1)).toMatchObject({ action: 'press', keys: ['ctrl', 'shift', 't'] })
    const storage = Object.fromEntries(host.storage)
    host.dispose()
    await open('sideways', { session: 'c2' }, acme(), { storage, env: { width: 844, height: 390 } })
    expect(visible(host, 'chord-ctrl+shift+t')).toBe(true)
    expect(host.findAll('key-tab')).toHaveLength(0)
  })

  it('what a device kept and nobody can press is left out', async () => {
    const storage = { keys: ['esc', 'esc', 7, 'Not A Key', 'ctrl+c', 'a+b+c+d+e'], controls: 'maybe' }
    await open('wheel', { session: 'c2' }, acme(), { storage })
    await host.press('keys-edit')
    await host.tick(100)
    expect(host.keys('my-keys')).toEqual(['esc', 'ctrl+c'])
    await host.press('keys-reset')
    expect(host.keys('my-keys')).toHaveLength(16)
  })
})

describe('the picture as a trackpad', () => {
  const values = { session: 'c2', x: 12, y: 34, seq: 1_766_000_000_123, dx: -30, dy: 40 }
  const wire = (does: string) => finger(host, 'wheel-screen', does, values).payload
  const point = () => host.prop('wheel-screen', 'point')
  /** The worker says that the pointer is on this pixel of 1280 × 800. */
  const goes = async (x: number, y: number, more = {}) => {
    const where = { session_id: 'c2', x, y, width: 1280, height: 800, moves: x, timestamp: NOW, ...more }
    await host.emitObserved('computer::on-pointer', where)
  }

  it('is a press away: a drag moves the pointer, a tap clicks there and a hold right-clicks', async () => {
    await open('wheel', { session: 'c2' })
    expect(wire('scroll')).toMatchObject({ action: 'scroll', scroll_px: [-30, 40] })
    // Nobody asks for a finger held there: the app would make no tap of a slow press then.
    await expect(host.longPress('wheel-screen', [12, 34])).rejects.toThrow('not subscribed')

    await host.press('trackpad')
    expect(host.prop('trackpad', 'active')).toBe(true)
    expect(host.toasts.at(-1)?.text).toBe('Drag to move the pointer, tap to click, hold to right-click')
    expect(host.prop('how', 'text')).toBe('A drag moves the pointer. A tap clicks.')
    const { holder } = holds()[0]
    expect(wire('tap')).toEqual({
      session_id: 'c2',
      holder,
      action: 'click',
      at_pointer: true,
      seen_frame: values.seq,
    })
    expect(wire('scroll')).toEqual({ session_id: 'c2', holder, action: 'move', pointer_px: [-30, 40] })
    // The app keeps the picture still: a finger on an enlarged one moves the pointer too.
    expect(host.prop('wheel-screen', 'zoom')).toBe(false)
    await host.longPress('wheel-screen', [12, 34])
    expect(did().at(-1)).toEqual({ session_id: 'c2', holder, action: 'right_click', at_pointer: true })

    await host.press('trackpad')
    expect(wire('tap')).toMatchObject({ x: 12, y: 34 })
    expect(host.prop('wheel-screen', 'zoom')).toBe(true)
    await expect(host.longPress('wheel-screen', [12, 34])).rejects.toThrow('not subscribed')
  })

  it('taking the wheel with it on starts no live picture anew', async () => {
    // One that keeps its shape: another shape is a reason of its own.
    const world = theirs()
    world.sessions = world.sessions.map((s) => ({ ...s, resizable: false }))
    await open('wheel', { session: 'c2' }, world, { storage: { trackpad: true } })
    const before = JSON.stringify(host.prop('wheel-screen', 'wire'))
    expect(before).toContain('at_pointer')
    await host.press('take-again')
    await host.tick(1_000)
    expect(host.prop('wheel-screen', 'mode')).toBe('interact')
    expect(JSON.stringify(host.prop('wheel-screen', 'wire'))).toBe(before)
  })

  it('shows the pointer where the worker has it, from the start', async () => {
    await open('wheel', { session: 'c2' })
    const pressed = point()
    await host.press('trackpad')
    expect(did()).toEqual([expect.objectContaining({ action: 'move', pointer_px: [0, 0] })])
    expect(point()).toBeUndefined()
    await goes(320, 200)
    expect(point()).toEqual({ x: 320.5 / 1280, y: 200.5 / 800, hue: 'blue' })
    // Another computer's, one that comes late, and nothing one can read.
    await goes(900, 100, { session_id: 'c1' })
    await goes(10, 10)
    await goes(900, 100, { width: 0 })
    expect(point()).toMatchObject({ x: 320.5 / 1280 })
    await host.press('trackpad')
    expect(point()).toEqual(pressed)
    await goes(1000, 100)
    expect(point()).toEqual(pressed)
  })

  it('what is in view goes along with the pointer, and not before it is near its side', async () => {
    await open('wheel', { session: 'c2' })
    await host.press('trackpad')
    const region = () => host.prop('wheel-screen', 'region') as [number, number, number, number]
    if (host.prop('near', 'text') === 'Larger') await host.press('near')
    const [, , w, h] = region()
    await goes(640, 400)
    const middle = region()
    await goes(600, 410, { moves: 700 })
    expect(region()).toEqual(middle)
    await goes(1279, 799)
    expect(region()[0]).toBeCloseTo(1 - w)
    expect(region()[1]).toBeCloseTo(1 - h)
    await goes(1270, 790, { moves: 5000 })
    expect(region()[0]).toBeCloseTo(1 - w)
    await goes(0, 0, { moves: 6000 })
    expect(region()).toEqual([0, 0, w, h])
    await host.press('near')
    await goes(1279, 799, { moves: 7000 })
    expect(region()).toBeUndefined()
  })

  it('is what this device had the last time, in every shape', async () => {
    await open('wheel', { session: 'c2' })
    await host.press('trackpad')
    const storage = Object.fromEntries(host.storage)
    for (const env of [undefined, { width: 844, height: 390 }, { width: 1024, height: 768 }]) {
      host.dispose()
      await open(env ? 'sideways' : 'wheel', { session: 'c2' }, acme(), { storage, ...(env ? { env } : {}) })
      expect(host.prop('trackpad', 'active')).toBe(true)
      expect(wire('tap')).toMatchObject({ at_pointer: true })
    }
    host.dispose()
    await open('wheel', { session: 'c2' }, acme(), { storage: { trackpad: 'yes' } })
    expect(host.prop('trackpad', 'active')).toBeFalsy()
  })

  it('there is none beside a mouse', async () => {
    const env = { platform: 'macos' as const, width: 1200, height: 800 }
    await open('wheel', { session: 'c2' }, acme(), { env, storage: { trackpad: true } })
    expect(host.findAll('trackpad')).toEqual([])
    expect(wire('tap')).toMatchObject({ x: 12, y: 34 })
  })

  it('who only watches moves no pointer', async () => {
    await open('wheel', { session: 'c2' }, theirs(), { storage: { trackpad: true } })
    expect(did()).toEqual([])
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
    expect(host.prop('wheel-screen', 'zoom')).toBe(true)
  })
})

describe('something else has the wheel', () => {
  it('nothing is taken from them until the person says so', async () => {
    await open('wheel', { session: 'c2' }, theirs())
    await host.tick(30_000)
    expect(holds()).toEqual([])
    expect(host.prop('lost-text', 'text')).toBe('Something else took control')
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
    expect(host.prop('key-esc', 'enabled')).toBe(false)
    expect(host.prop('take-again', 'text')).toBe('Take it over')
    await host.press('take-again')
    await host.tick(100)
    expect(holds()).toHaveLength(1)
    expect(read(host)[0]).toBe('You are in control')
  })

  it('the wall says what taking it does to them, and a no leaves it', async () => {
    const asked: string[] = []
    let yes = false
    const ui = {
      confirm: (args: unknown) => {
        asked.push((args as { message: string }).message)
        return yes
      },
    }
    await open('root', {}, theirs(), { ui })
    await host.press('wheel')
    expect(asked).toEqual([
      'Something else has been in control for 2 min: another phone or window, or a program. Its clicks stop reaching the computer.',
    ])
    expect(host.deck).toHaveLength(1)
    yes = true
    await host.press('wheel')
    await host.tick(200)
    expect(host.deck.at(-1)?.name).toBe('wheel')
    expect(read(host)[0]).toBe('You are in control')
  })

  it('the yes is about the one who had it, not about one who took it since', async () => {
    const world = theirs()
    const ui = {
      confirm: () => {
        world.sessions = [{ ...SANDBOX, ...held(world, 'c2', NOW, 'a third phone', 600) }]
        return true
      },
    }
    await open('root', {}, world, { ui })
    await host.press('wheel')
    await host.tick(500)
    expect(host.deck.at(-1)?.name).toBe('wheel')
    expect(host.prop('lost-text', 'text')).toBe('Something else took control')
    expect(holds()).toEqual([])
    expect(world.words?.c2).toBe('a third phone')
  })

  it('they take it: this page stops asking, and says it when they leave', async () => {
    const world = await open('wheel', { session: 'c2' })
    await changes(host, world, 'c2', held(world, 'c2', NOW + 200, 'another phone', 600))
    const asked = holds().length
    await host.tick(30_000)
    expect(holds()).toHaveLength(asked)
    expect(host.prop('lost-text', 'text')).toBe('Something else took control')
    expect(host.prop('how', 'text')).toBe('Only watching, nothing is sent')
    await changes(host, world, 'c2', { hold: undefined })
    expect(host.prop('lost-text', 'text')).toBe('Nobody is in control now')
    expect(host.prop('take-again', 'text')).toBe('Take it')
    // There is nothing of theirs to give back, and nothing says that it was.
    expect(host.prop('give-back', 'text')).toBe('Leave')
    const said = host.toasts.length
    await host.press('give-back')
    await host.tick(100)
    expect([holds().length, host.toasts.length]).toEqual([asked, said])
  })
})

describe('only the screen', () => {
  const wide = { env: { width: 844, height: 390 } }

  it('sideways, at the wheel: a way out one can see, the keys at the sides', async () => {
    await open('sideways', { session: 'c2' }, acme(), wide)
    expect(host.find({ type: 'Page' }).props?.topBar).toBe(false)
    expect(host.prop('leave', 'label')).toBe('Show the whole page')
    await host.press('key-enter')
    await host.press('chord-paste')
    await host.press('key-space')
    expect(did().map((c) => c.keys)).toEqual([['enter'], ['ctrl', 'v'], ['space']])
    expect(visible(host, 'text')).toBe(false)
    await host.press('keyboard')
    expect(visible(host, 'text')).toBe(true)
  })

  it('upright it has the same', async () => {
    await open('sideways', { session: 'c2' })
    expect(host.prop('leave', 'label')).toBe('Show the whole page')
    expect(visible(host, 'key-esc') && visible(host, 'give-back')).toBe(true)
  })

  it('watching, nothing is taken and nothing is sent', async () => {
    await open('sideways', { session: 'c2', watch: true }, acme(), wide)
    expect(host.prop('live', 'mode')).toBe('view')
    expect(host.prop('leave', 'label')).toBe('Leave the full screen')
    expect([holds(), did()]).toEqual([[], []])
  })
})

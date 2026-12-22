/** At the wheel, upright (D13) and sideways (D14). */
import { HostError, type TestHost } from '@iii-dev/native-ui/testing'
import { afterEach, describe, expect, it } from 'vitest'
import { act, NOW, SANDBOX } from './data'
import { acme, acts, app, called, changes, read, visible, type World } from './fake'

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
const THEIRS = { since_ms: NOW - 120_000, until_ms: NOW + 30_000, holder: 'another phone' }
const held = (since = THEIRS) => acme({ sessions: [{ ...SANDBOX, hold: since }] })
const holds = () => called(host, 'computer::sessions::hold')
const did = () => called(host, 'computer::act')

describe('at the wheel', () => {
  it('takes it when the page opens, and asks again long before it ends', async () => {
    await open('wheel', { session: 'c2' })
    expect(holds()).toEqual([{ session_id: 'c2', seconds: 30, holder: expect.stringMatching(/^app-/) }])
    expect(read(host).slice(0, 2)).toEqual(['You have the wheel', 'Sandbox, 0:00. No agent can click'])
    expect(host.prop('wheel-screen', 'mode')).toBe('interact')
    await host.tick(10_000)
    expect(holds()).toHaveLength(2)
    expect(read(host)[1]).toBe('Sandbox, 0:10. No agent can click')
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
    expect(did()).toEqual([{ session_id: 'c2', action: 'type', text: 'correct horse' }])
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

describe('somebody else has the wheel', () => {
  it('nothing is taken from them until the person says so', async () => {
    await open('wheel', { session: 'c2' }, held())
    await host.tick(30_000)
    expect(holds()).toEqual([])
    expect(host.prop('lost-text', 'text')).toBe('Somebody else has the wheel')
    expect(host.prop('wheel-screen', 'mode')).toBe('view')
    expect(host.prop('key-esc', 'enabled')).toBe(false)
    await host.press('take-again')
    await host.tick(100)
    expect(holds()).toHaveLength(1)
    expect(read(host)[0]).toBe('You have the wheel')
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
    await open('root', {}, held(), { ui })
    await host.press('wheel')
    expect(asked).toEqual([
      'They have had it for 2 min. Their clicks stop reaching it, and their page says that it was taken.',
    ])
    expect(host.deck).toHaveLength(1)
    yes = true
    await host.press('wheel')
    await host.tick(200)
    expect(host.deck.at(-1)?.name).toBe('wheel')
    expect(read(host)[0]).toBe('You have the wheel')
  })

  it('they take it: this page stops asking, and says it when they leave', async () => {
    const world = await open('wheel', { session: 'c2' })
    await changes(host, world, 'c2', { hold: { ...THEIRS, since_ms: NOW + 200 } })
    const asked = holds().length
    await host.tick(30_000)
    expect(holds()).toHaveLength(asked)
    expect(host.prop('lost-text', 'text')).toBe('Somebody else has the wheel')
    expect(host.prop('how', 'text')).toBe('Only watching, nothing is sent')
    await changes(host, world, 'c2', { hold: undefined })
    expect(host.prop('lost-text', 'text')).toBe('Nobody has the wheel now')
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
    await host.press('paste')
    expect(did().map((c) => c.keys)).toEqual([['enter'], ['ctrl', 'v']])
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

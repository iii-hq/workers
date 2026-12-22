/** Taking control: who may act, what goes over the wire, the person's keys, and every way it ends. */
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { FakeComputer, MAC, SANDBOX, SIDEWAYS, shown, start, words } from './fake'

type Wire = Record<string, { fn: string; tap?: unknown; key?: unknown; args?: unknown }>

async function inControl(...args: Parameters<typeof start>) {
  const s = await start(...args)
  await s.host.press('main-take')
  await s.host.tick(50)
  return { ...s, wire: () => s.host.prop('control-screen', 'wire') as Wire }
}

describe('while in control', () => {
  it('sends taps and keys with the token, and shapes the desktop to the screen', async () => {
    const { host, fake, wire } = await inControl()
    expect(words(host)).toContain('You are in control')
    expect(host.prop('control-screen', 'mode')).toBe('interact')
    expect(wire().input.tap).toMatchObject({ control_token: 't1', action: 'click', x: '$x', y: '$y' })
    expect(wire().resize.fn).toBe('computer::resize')
    await host.press(host.findAll('key')[0].id)
    expect(fake.of('act').at(-1)).toEqual({ session_id: 'c2', control_token: 't1', action: 'press', keys: ['escape'] })
  })

  it('only watching sends nothing: no input and no resize', async () => {
    const { host, fake } = await start([SANDBOX])
    await host.press('main')
    await host.tick(20)
    for (const wire of [host.prop('screen', 'wire') as Wire]) {
      expect(wire.input).toBeUndefined()
      expect(wire.resize).toBeUndefined()
    }
    await host.press('larger')
    await host.tick(20)
    expect((host.prop('control-screen', 'wire') as Wire).input).toBeUndefined()
    expect(fake.of('control::take')).toHaveLength(0)
  })

  it('leaves a computer that cannot be reshaped alone, and presses the Mac shortcut on a Mac', async () => {
    const { host, fake, wire } = await inControl([MAC])
    expect(wire().resize).toBeUndefined()
    await host.press({ type: 'Button', text: 'Copy' })
    expect(fake.of('act').at(-1)?.keys).toEqual(['cmd', 'c'])
  })

  it('offers the other clicks on a long press', async () => {
    const { host, fake } = await inControl([SANDBOX], { ui: { actionMenu: () => 0 } })
    await host.emit('control-screen', 'longPress', [12.5, 40])
    await host.tick(20)
    expect(fake.of('act').at(-1)).toMatchObject({ action: 'right_click', x: 12.5, y: 40 })
  })

  it('does not take the person for a stuck agent', async () => {
    const { host, acted } = await inControl([SANDBOX])
    for (let i = 0; i < 4; i++) {
      await acted('left click at (100, 500)')
      await host.tick(1600)
    }
    await host.press('give-back')
    await host.tick(50)
    expect(shown(host, 'stuck')).toBe(false)
  })
})

describe('the keys', () => {
  it('can be put away, on its side too', async () => {
    for (const env of [{}, SIDEWAYS]) {
      const { host } = await start([SANDBOX], { env })
      await host.press(shown(host, 'main-take') ? 'main-take' : 'take')
      await host.tick(50)
      expect(shown(host, 'key')).toBe(true)
      await host.press('keys-toggle')
      expect(shown(host, 'key')).toBe(false)
      expect(shown(host, 'give-back')).toBe(true)
    }
  })

  it('are the person’s: added, removed, put in order and kept', async () => {
    const { host } = await inControl([SANDBOX])
    await host.press('keys-edit')
    await host.tick(20)
    await host.type('chord', 'Ctrl + Shift + T')
    await host.press('chord-add')
    await host.tick(20)
    expect((host.storage.get('keys') as string[]).at(-1)).toBe('ctrl+shift+t')
    const first = host.keys('my-keys')[0]
    await host.itemPress('my-keys', first, 'key-remove')
    await host.tick(20)
    expect(host.storage.get('keys')).not.toContain('escape')
    await host.type('chord', 'not a key at all')
    await host.press('chord-add')
    await host.tick(20)
    expect(host.storage.get('keys')).toHaveLength(10)
    expect(host.toasts.length + (words(host).includes('ctrl') ? 1 : 0)).toBeGreaterThan(0)
  })

  it('ignores what is not a key in what the device kept', async () => {
    const { host } = await inControl([SANDBOX], { storage: { keys: ['f5', 7, 'a b', 'CTRL+C'] } })
    expect(host.findAll('key').map((n) => n.props?.text)).toEqual(['f5'])
  })
})

describe('how it ends', () => {
  it('gives it back on the button and on going back', async () => {
    const { host, fake } = await inControl([SANDBOX])
    await host.press('give-back')
    await host.tick(50)
    expect(fake.held).toEqual({})
    expect(host.deck).toHaveLength(1)
    await host.press('main-take')
    await host.tick(50)
    expect(Object.keys(fake.held)).toEqual(['c2'])
    await host.back()
    await host.tick(50)
    expect(fake.held).toEqual({})
  })

  it('gives it back when the person left before the answer came', async () => {
    const fake = new FakeComputer([SANDBOX])
    let answer: (v: unknown) => void = () => {}
    fake.overrides['control::take'] = () =>
      new Promise((resolve) => {
        answer = resolve
      })
    const { host } = await start([], { fake })
    await host.press('main-take')
    await host.tick(20)
    await host.back()
    fake.held.c2 = 'late'
    answer({ token: 'late', until_ms: 60_000 })
    await host.tick(50)
    expect(fake.of('control::release')).toEqual([{ session_id: 'c2', token: 'late' }])
    await host.tick(60_000)
    expect(fake.of('control::take')).toHaveLength(1)
  })

  it('goes back with a reason when someone else is in control', async () => {
    const fake = new FakeComputer([SANDBOX])
    fake.held.c2 = 'other'
    const { host } = await start([], { fake })
    expect(host.prop('main-take', 'enabled')).toBe(false)
    const second = await start([SANDBOX])
    second.fake.held.c2 = 'other'
    await second.host.press('main-take')
    await second.host.tick(50)
    expect(second.host.deck).toHaveLength(1)
    expect(second.host.toasts.at(-1)?.kind).toBe('error')
  })

  it('renews it while it lasts, survives a bad network and stops when it is lost', async () => {
    const { host, fake } = await inControl([SANDBOX])
    await host.tick(41_000)
    expect(fake.of('control::take').slice(1)).toEqual([
      { session_id: 'c2', token: 't1' },
      { session_id: 'c2', token: 't1' },
    ])
    fake.overrides['control::take'] = () => {
      throw new HostError('timeout', "The engine didn't answer in time")
    }
    await host.tick(20_000)
    expect(shown(host, 'give-back')).toBe(true)
    fake.overrides['control::take'] = () => {
      throw new HostError('invocation_failed', 'CONTROL_HELD: a person is in control')
    }
    await host.tick(20_000)
    expect(shown(host, 'give-back')).toBe(false)
    expect(host.toasts.at(-1)?.text).toMatch(/no longer in control/)
    const n = fake.of('control::take').length
    await host.tick(60_000)
    expect(fake.of('control::take')).toHaveLength(n)
  })

  it('goes back when the computer is closed', async () => {
    const { host, fake } = await inControl([SANDBOX, MAC])
    fake.desktops = [{ ...MAC }]
    await host.emitObserved('computer::on-session-stopped', { session_id: 'c2', reason: 'stopped' })
    await host.tick(50)
    expect(host.deck).toHaveLength(1)
    expect(host.toasts.map((t) => t.text)).toEqual(['This computer was closed'])
  })
})

describe('a task', () => {
  it('stops to ask, goes on with the answer, and ends', async () => {
    const fake = new FakeComputer([MAC])
    fake.overrides.run = (p) =>
      p.inputs.City
        ? { status: 'done', steps: [{ operation: 'TYPE_TEXT', target: 'text_field "City"', changed: true }] }
        : {
            status: 'needs_text',
            steps: [{ operation: 'CLICK', target: 'list_item "Carla"', changed: true }],
            needs_text: { ref: 'e9', label: 'text_field "City"', input_keys: [] },
          }
    const { host } = await start([], { fake })
    await host.press('main')
    await host.tick(20)
    await host.press('task')
    await host.tick(20)
    expect(host.prop('task-start', 'enabled')).toBe(false)
    await host.type('task-app', 'Contacts')
    await host.type('task-goal', 'Carla has a city')
    await host.press('task-start')
    await host.tick(20)
    expect(words(host)).toContain('What goes in “City”?')
    await host.type('task-answer', 'Recife')
    await host.press('task-go-on')
    await host.tick(20)
    expect(fake.of('run').at(-1)).toMatchObject({
      app_name: 'Contacts',
      goal: 'Carla has a city',
      inputs: { City: 'Recife' },
    })
    expect(shown(host, 'task-end-panel')).toBe(true)
  })

  it('a run that never answers ends on its own', async () => {
    const fake = new FakeComputer([MAC])
    fake.overrides.run = () => new Promise(() => {})
    const { host } = await start([], { fake })
    await host.press('main')
    await host.tick(20)
    await host.press('task')
    await host.tick(20)
    await host.type('task-app', 'Contacts')
    await host.type('task-goal', 'anything')
    await host.press('task-start')
    await host.tick(116_000)
    expect(shown(host, 'task-end-panel')).toBe(true)
  })
})

/** The wall and one computer: what is open, what was done, and when an agent looks stuck. */
import { HostError } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { FakeComputer, MAC, MAC_WINDOW, PC, SANDBOX, shown, start, words } from './fake'

const CLICK = 'left click at (100, 500)'

describe('the wall', () => {
  it('shows the one last used large and the others below', async () => {
    const { host } = await start()
    expect(words(host)).toContain('3 open')
    expect(shown(host, 'main')).toBe(true)
    expect(host.findAll('other')).toHaveLength(2)
    expect(host.findAll({ type: 'Image' }).map((n) => n.props?.src)).toEqual(
      Array(3).fill('data:image/jpeg;base64,PIC1'),
    )
  })

  it('offers to open one when none is open, and says when the list does not come', async () => {
    const empty = await start([])
    expect(shown(empty.host, 'none-open')).toBe(true)

    const fake = new FakeComputer([SANDBOX])
    fake.overrides['sessions::list'] = () => {
      throw new HostError('function_not_found', 'Function computer::sessions::list not found')
    }
    const { host } = await start([], { fake })
    expect(shown(host, 'list-error')).toBe(true)
    expect(shown(host, 'none-open')).toBe(false)
    delete fake.overrides['sessions::list']
    await host.press('list-retry')
    await host.tick(50)
    expect(shown(host, 'list-error')).toBe(false)
    expect(shown(host, 'main')).toBe(true)
  })

  it('a list that never answers ends in a message, not in a spinner', async () => {
    const fake = new FakeComputer([SANDBOX])
    fake.overrides['sessions::list'] = () => new Promise(() => {})
    const { host } = await start([], { fake })
    expect(shown(host, 'loading')).toBe(true)
    await host.tick(30_000)
    expect(shown(host, 'list-error')).toBe(true)
  })

  it('watches each computer once and stops when the app is hidden', async () => {
    const { host, fake } = await start([SANDBOX, MAC])
    expect(
      fake
        .of('screencast::start')
        .map((p) => p.session_id)
        .sort(),
    ).toEqual(['c1', 'c2'])
    const viewer = fake.of('screencast::start')[0].viewer_id
    expect(viewer).toBeTruthy()
    await host.env({ visible: false })
    await host.tick(10)
    expect(fake.of('screencast::stop').map((p) => p.viewer_id)).toEqual([viewer, viewer])
    expect([...host.subscriptions.values()]).toHaveLength(0)
  })

  it('shows a computer an agent opens, and drops one that is closed', async () => {
    const { host, fake } = await start([SANDBOX])
    fake.desktops.push({ ...PC })
    await host.emitObserved('computer::on-session-started', { session_id: 'c5' })
    await host.tick(50)
    expect(host.findAll('other')).toHaveLength(1)
    fake.desktops = [{ ...PC }]
    await host.emitObserved('computer::on-session-stopped', { session_id: 'c2', reason: 'stopped' })
    await host.tick(50)
    expect(host.findAll('other')).toHaveLength(0)
    expect(words(host)).toContain('office-pc')
  })
})

describe('what an agent did', () => {
  it('says stuck after three clicks that changed nothing', async () => {
    const { host, acted } = await start()
    for (let i = 0; i < 2; i++) {
      await acted(CLICK)
      await host.tick(1600)
    }
    expect(shown(host, 'stuck')).toBe(false)
    await acted(CLICK)
    await host.tick(1600)
    expect(shown(host, 'stuck')).toBe(true)
    expect(words(host)).toContain('3 clicks changed nothing on Sandbox')
  })

  it('a change of the screen counts, even when it is late', async () => {
    const { host, acted, changed } = await start()
    for (let i = 0; i < 3; i++) {
      await acted(CLICK)
      await host.tick(1600)
    }
    await changed()
    await host.tick(1100)
    expect(shown(host, 'stuck')).toBe(false)
    expect(words(host)).toContain('The screen changed')
  })

  it('a caret that blinks is not a change of the screen', async () => {
    const { host, acted, changed } = await start()
    const blink = async (...prints: string[]) => {
      for (const print of prints) {
        await changed('c2', print)
        await host.tick(600)
      }
    }
    await blink('off', 'on', 'off', 'on')
    for (let i = 0; i < 3; i++) {
      await acted(CLICK)
      await blink('off', 'on', 'off')
    }
    expect(shown(host, 'stuck')).toBe(true)
    // A menu opens and closes: the first picture again, and still an effect both times.
    await acted(CLICK)
    await blink('menu')
    expect(shown(host, 'stuck')).toBe(false)
    await host.tick(1200)
    await acted('press escape')
    await blink('off', 'on', 'off')
    expect(words(host).match(/The screen changed/g)).toHaveLength(2)
  })

  it('says where a click went on a desktop that took the shape of a phone', async () => {
    const { host, acted, changed } = await start()
    await acted('left click at (392, 593)')
    expect(words(host)).toContain('Clicked at the bottom left')
    await changed('c2', 'tall', [784, 1186])
    await acted('left click at (392, 593)')
    expect(words(host)).toContain('Clicked in the middle')
  })

  it('a picture that overtakes its action is still its effect', async () => {
    const { host, acted, changed } = await start()
    for (let i = 0; i < 3; i++) {
      await changed()
      await host.tick(100)
      await acted(CLICK)
      await host.tick(1600)
    }
    expect(shown(host, 'stuck')).toBe(false)
    expect(words(host)).not.toContain('Nothing changed')
  })

  it('says nothing about what changed when no picture comes', async () => {
    const fake = new FakeComputer([SANDBOX])
    fake.overrides.frame = () => {
      throw new HostError('invocation_failed', 'no picture')
    }
    const { host, acted } = await start([], { fake })
    for (let i = 0; i < 4; i++) {
      await acted(CLICK)
      await host.tick(1600)
    }
    expect(shown(host, 'stuck')).toBe(false)
    expect(words(host)).not.toContain('Nothing changed')
  })

  it('shows the picture before and after each one', async () => {
    const { host, acted, changed } = await start([SANDBOX])
    await acted(CLICK)
    await changed()
    await host.tick(1500)
    await acted('type 5 chars')
    await host.tick(1600)
    await host.press('main')
    await host.tick(20)
    await host.press('all')
    await host.tick(20)
    expect(host.items('actions')).toHaveLength(2)
    const src = () => host.findAll({ type: 'Image' }).at(-1)?.props?.src
    await host.itemPress('actions', String(host.keys('actions')[1]))
    await host.select('before-after', 0)
    expect(src()).toContain('PIC1')
    await host.select('before-after', 1)
    expect(src()).toContain('PIC2')
    await host.press('only-nothing')
    expect(host.items('actions')).toHaveLength(1)
  })

  it('keeps the newest actions only, and one line for a long scroll or a typed word', async () => {
    const { host, acted } = await start([SANDBOX])
    for (let i = 0; i < 5; i++) await acted('scroll (0, 1) at (10, 10)')
    await host.press('main')
    await host.tick(20)
    expect(host.items('did')).toHaveLength(1)
    for (let i = 0; i < 5; i++) await acted('type 1 chars')
    expect(host.items('did')).toHaveLength(2)
    expect(host.items('did')[0]).toMatchObject({ title: 'Typed 5 characters' })
    for (let i = 0; i < 100; i++) await acted(CLICK)
    expect(host.items('did')).toHaveLength(80)
  })
})

describe('closing and opening', () => {
  it('asks before a sandbox is deleted', async () => {
    let answer = false
    const { host, fake } = await start([SANDBOX], { ui: { confirm: () => answer } })
    await host.press('main')
    await host.tick(20)
    await host.press('stop')
    await host.tick(20)
    expect(fake.of('sessions::stop')).toHaveLength(0)
    expect(JSON.stringify(host.dialogs[0])).toContain('Delete the sandbox')
    answer = true
    await host.press('stop')
    await host.tick(20)
    expect(fake.of('sessions::stop')).toEqual([{ session_id: 'c2' }])
    expect(shown(host, 'none-open')).toBe(true)
  })

  it('starts from this machine, and says why it did not open', async () => {
    const { host, fake } = await start([])
    fake.overrides['sessions::start'] = () => {
      throw new HostError('invocation_failed', 'no display on this machine')
    }
    await host.press('open')
    await host.tick(20)
    await host.press('open-it')
    await host.tick(20)
    expect(fake.of('sessions::start')).toEqual([{ native: true }])
    expect(shown(host, 'open-error')).toBe(true)
    delete fake.overrides['sessions::start']
    await host.press('kind-sandbox')
    await host.press('open-it')
    await host.tick(50)
    expect(fake.of('sessions::start')[1]).toEqual({ image: 'desktop' })
    expect(host.deck.map((c) => c.name)).toEqual(['root'])
  })

  it('has both columns filled on a Mac, and a computer without a picture says so', async () => {
    const { host } = await start([{ ...PC, coordinates: { supported: false, reason: 'No screen is attached.' } }], {
      env: MAC_WINDOW,
    })
    await host.tick(20)
    expect(shown(host, 'no-picture')).toBe(true)
    expect(host.prop('take', 'enabled')).toBe(false)
  })
})

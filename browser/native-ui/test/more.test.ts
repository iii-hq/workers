/** The three dots of a page: a sheet on what is touched, a menu at the pointer on a computer. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { WIRE } from '../src/api'
import { callsOf, choose, exists, FakeBrowser, type FakeTab, isOpen, openTab, start } from './fake'

const SHOP: FakeTab = { session_id: 's1', url: 'https://shop.acme.example/orders', title: 'Orders' }
const MAC = { platform: 'macos', windowClass: 'wide' } as const

async function opened(options: Parameters<typeof start>[0] = {}, tab: Partial<FakeTab> = {}, others: FakeTab[] = []) {
  const fake = new FakeBrowser([{ ...SHOP, ...tab }, ...others])
  const { host } = await start({ fake, ...options })
  await openTab(host, 's1')
  await host.emit('screen', 'frame', [390, 700, false])
  return { host, fake }
}
const props = (host: TestHost, tag: string) => host.find(tag).props ?? {}
const labels = (host: TestHost) =>
  (host.menus.at(-1) as { actions: { label: string }[] }).actions.map((action) => action.label)

describe('the sheet', () => {
  it('names the page, and what is done elsewhere closes it', async () => {
    const { host } = await opened()
    expect(isOpen(host, 'more')).toBe(false)
    const does: [string, () => unknown][] = [
      ['more-reload', () => callsOf(host, 'browser::history').at(-1)?.action === 'reload'],
      ['more-forward', () => callsOf(host, 'browser::history').at(-1)?.action === 'forward'],
      ['more-picture', () => callsOf(host, 'browser::screenshot').length === 1],
      ['more-find', () => exists(host, 'find-bar')],
      ['more-type', () => props(host, 'screen').keyboard === true],
      ['more-outside', () => host.opened.at(-1) === SHOP.url],
      ['more-wrong', () => isOpen(host, 'wrong')],
    ]
    for (const [tag, done] of does) {
      await host.press('tab-menu')
      expect(isOpen(host, 'more')).toBe(true)
      expect(props(host, 'more-title').text).toBe('Orders')
      expect(done(), `${tag} before`).toBeFalsy()
      await host.press(tag)
      expect(done(), tag).toBeTruthy()
      expect(isOpen(host, 'more')).toBe(false)
      // It lies over the bar with the three dots.
      if (tag === 'more-find') await host.press('find-close')
    }
    // The picture's own: what to do with it.
    expect(host.menus).toHaveLength(1)
  })

  it('can be put away, by a swipe', async () => {
    const { host } = await opened()
    await host.press('tab-menu')
    await host.emit('more', 'dismiss')
    expect(isOpen(host, 'more')).toBe(false)
  })

  it('the address is copied and shared with the sheet still there', async () => {
    const { host } = await opened()
    await host.press('tab-menu')
    await host.press('more-copy')
    await host.press('more-share')
    expect(host.clipboard).toEqual([SHOP.url])
    expect(host.shared).toEqual([{ text: SHOP.url, title: 'Orders' }])
    expect(isOpen(host, 'more')).toBe(true)
  })

  it('counts what went wrong as it comes, and says nothing of none', async () => {
    const { host } = await opened()
    await host.press('tab-menu')
    expect(exists(host, 'more-wrong-count')).toBe(false)
    const tell = (wrong: number) =>
      host.emitObserved('browser::on-session-updated', { session_id: 's1', active: true, wrong, timestamp: 1 })
    await tell(3)
    expect(props(host, 'more-wrong-count').text).toBe('3')
    await tell(0)
    expect(exists(host, 'more-wrong-count')).toBe(false)
  })

  it('stays away as a tab comes back that a read had missed', async () => {
    const { host, fake } = await opened()
    await host.press('tab-menu')
    const { tabs } = fake
    for (const there of [[], tabs]) {
      fake.tabs = there
      await host.emitObserved('browser::on-session-updated', { session_id: 's9', active: true, timestamp: 1 })
      await host.tick(150)
      expect(exists(host, 'screen')).toBe(there.length > 0)
      expect(isOpen(host, 'more')).toBe(false)
    }
  })

  it('says the size that was asked for last, whichever answer comes first', async () => {
    const fake = new FakeBrowser([SHOP])
    const { host } = await start({ fake })
    fake.hold('browser::zoom')
    await openTab(host, 's1')
    await host.press('tab-menu')
    await host.press('zoom-in')
    await host.press('zoom-in')
    const [read, once, twice] = fake.waiting('browser::zoom')
    for (const [answer, level] of [
      [twice, 125],
      [once, 110],
      [read, 100],
    ] as const) {
      answer.resolve({ ok: true, level })
      await host.settle()
      expect(props(host, 'zoom-reset').text).toBe('125%')
    }
  })

  it('the page grows and shrinks behind it, step by step', async () => {
    const { host, fake } = await opened()
    await host.press('tab-menu')
    await host.press('zoom-in')
    await host.press('zoom-in')
    expect(props(host, 'zoom-reset').text).toBe('125%')
    await host.press('zoom-out')
    expect(props(host, 'zoom-reset').text).toBe('110%')
    fake.overrides['browser::zoom'] = () => Promise.reject(new Error('It went to sleep'))
    await host.press('zoom-in')
    expect(props(host, 'zoom-reset').text).toBe('110%')
    expect(host.toasts.at(-1)?.text).toContain('It went to sleep')
    delete fake.overrides['browser::zoom']
    await host.press('zoom-reset')
    expect(props(host, 'zoom-reset').text).toBe('100%')
    expect(isOpen(host, 'more')).toBe(true)
  })

  it('a blank page has no address to give away', async () => {
    const { host } = await opened({}, { url: 'about:blank', title: '' })
    await host.press('tab-menu')
    expect(exists(host, 'more-copy')).toBe(false)
    expect(exists(host, 'more-share')).toBe(false)
  })

  it('a page only to look at has nothing in it that changes the page', async () => {
    const { host } = await opened({}, { read_only: true })
    await host.press('tab-menu')
    expect(exists(host, 'more-type')).toBe(false)
    expect(exists(host, 'more-phone')).toBe(false)
    expect(exists(host, 'more-wrong')).toBe(true)
  })

  it('without a connection what needs one waits', async () => {
    const { host } = await opened()
    await host.press('tab-menu')
    await host.env({ online: false })
    for (const tag of ['reload', 'find', 'picture', 'record']) await host.press(`more-${tag}`)
    expect(props(host, 'more-forward').enabled).toBe(false)
    expect(isOpen(host, 'more')).toBe(true)
    expect(callsOf(host, 'browser::history')).toEqual([])
    expect(callsOf(host, 'browser::recording::start')).toEqual([])
    await host.env({ online: true })
    await host.press('more-reload')
    expect(callsOf(host, 'browser::history')).toHaveLength(1)
  })
})

describe('the site as a phone or as a computer sees it', () => {
  const screen = (host: TestHost) => {
    const { mobile = true, zoom = false, wire } = props(host, 'screen')
    return { mobile, zoom, wire: wire as typeof WIRE }
  }
  const size = (host: TestHost) => {
    const { width, height, device_scale_factor, mobile } = screen(host).wire.resize.args as Record<string, unknown>
    return [width, height, device_scale_factor, mobile]
  }

  it('a computer’s page is as wide as one, in the shape of the screen, and can be enlarged', async () => {
    const { host } = await opened()
    expect(screen(host)).toMatchObject({ mobile: true, zoom: false })
    await host.press('tab-menu')
    expect(props(host, 'more-phone-as').selected ?? 0).toBe(0)
    await host.select('more-phone-as', 1)
    expect(props(host, 'more-phone-as').selected).toBe(1)
    expect(screen(host)).toMatchObject({ mobile: false, zoom: true })
    expect(size(host)).toEqual([1280, 2297, 1, '$mobile'])
    // The picture has as many pixels as the page, no more.
    expect(screen(host).wire.stream.start.args.scale).toBe(1)
    expect(isOpen(host, 'more')).toBe(true)

    // Its own size, told back, is not the room it has.
    await host.emit('screen', 'frame', [1280, 2297, true])
    expect(size(host)).toEqual([1280, 2297, 1, '$mobile'])

    await host.select('more-phone-as', 0)
    expect(screen(host)).toMatchObject({ mobile: true, zoom: false, wire: WIRE })
  })

  it('a window as wide as a computer’s shows it as it is', async () => {
    const { host } = await opened({ env: MAC, ui: choose('Show the site as a computer') })
    await host.emit('screen', 'frame', [900, 700, false])
    await host.press('tab-menu')
    expect(screen(host)).toMatchObject({ mobile: false, zoom: false, wire: WIRE })
  })

  it('a screen that is unfolded is measured again', async () => {
    const { host } = await opened()
    await host.press('tab-menu')
    await host.select('more-phone-as', 1)
    await host.env({ windowClass: 'wide' })
    expect(screen(host).wire).toEqual(WIRE)
    await host.emit('screen', 'frame', [800, 600, true])
    expect(size(host)).toEqual([1280, 960, 1, '$mobile'])
  })

  it('is measured by its own tab, and again as its place changes', async () => {
    const env = { windowClass: 'wide', platform: 'ipados', width: 1180, height: 820 } as const
    const { host } = await opened({ env }, {}, [{ session_id: 's2', url: 'https://acme.example/', title: 'Acme' }])
    await host.emit('screen', 'frame', [800, 600, false])
    await host.press('tab-menu')
    await host.select('more-phone-as', 1)
    expect(size(host)).toEqual([1280, 960, 1, '$mobile'])
    // Another one, that somebody has open in a window of another shape.
    await openTab(host, 's2')
    await host.emit('screen', 'frame', [500, 1000, false])
    await openTab(host, 's1')
    expect(size(host)).toEqual([1280, 960, 1, '$mobile'])

    await host.env({ width: 820, height: 1180 })
    expect(screen(host).wire).toEqual(WIRE)
    // A picture from before it was turned.
    await host.emit('screen', 'frame', [1280, 960, false])
    expect(screen(host).wire).toEqual(WIRE)
    await host.emit('screen', 'frame', [500, 1000, false])
    expect(size(host)).toEqual([1280, 2560, 1, '$mobile'])
  })

  it('lets go of the part that was held: the page is another', async () => {
    const { host, fake } = await opened()
    fake.part = {
      tag: 'h1',
      attributes: {},
      outer_html: '<h1>Orders</h1>',
      text: 'Orders',
      bounds: { x: 0, y: 0, width: 9, height: 9 },
    }
    await host.emit('screen', 'longPress', [5, 5])
    expect(exists(host, 'held')).toBe(true)
    await host.press('tab-menu')
    await host.select('more-phone-as', 1)
    expect(exists(host, 'held')).toBe(false)
  })
})

describe('on a computer', () => {
  it('it is a menu at the button, with the same things in it', async () => {
    const { host } = await opened({ env: MAC, ui: choose(null, null) }, { wrong: 2 })
    await host.press('tab-menu')
    expect(exists(host, 'more')).toBe(false)
    expect(labels(host)).toEqual([
      'Find in page',
      'Zoom in',
      'Zoom out',
      'Actual size',
      'Picture',
      'Record',
      'Show the site as a computer',
      'What went wrong',
      'Console',
      'Network',
      'Where this tab was',
      'Copy the address',
      'Share the address',
      'Open in browser',
      'Forget this site…',
      'Close tab',
    ])
    const actions = (host.menus[0] as { actions: { label: string; hint?: string }[] }).actions
    expect(actions.find((a) => a.label === 'What went wrong')?.hint).toBe('2')
    expect(actions.find((a) => a.label === 'Actual size')?.hint).toBe('100%')
  })

  it('says the other way of showing the site, once it is shown so', async () => {
    const { host } = await opened({ env: MAC, ui: choose('Show the site as a computer', null) })
    await host.press('tab-menu')
    await host.press('tab-menu')
    expect(labels(host)).toContain('Show the site as a phone')
    expect(labels(host)).not.toContain('Show the site as a computer')
  })
})

/** The open tab (design §8.2-§8.4): the live view's props, the address bar, loading, history, menus, handoff. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { expect, it } from 'vitest'
import {
  always,
  callsOf,
  choose,
  crossTab,
  eachApp,
  exists,
  FakeBrowser,
  type FakeTab,
  ids,
  menu,
  openTab,
  shown,
  start,
  subsOf,
  TABS,
  tabObserver,
} from './fake'

const props = (host: TestHost, tag: string) => host.find(tag).props ?? {}

/** The RemoteScreen wire of the browser, as design §6.7 and the live view's contract write it. */
const WIRE = {
  stream: {
    start: {
      fn: 'browser::stream::start',
      args: {
        session_id: '$session',
        viewer_id: '$viewer',
        scale: '$scale',
        lease_ms: 20000,
        screen_width: '$sw',
        screen_height: '$sh',
      },
      renewMs: 6000,
    },
    answer: { fn: 'browser::stream::answer', args: { session_id: '$session', viewer_id: '$viewer', sdp: '$sdp' } },
    renew: {
      fn: 'browser::stream::renew',
      args: { session_id: '$session', viewer_id: '$viewer', scale: '$scale', lease_ms: 20000 },
    },
    stop: { fn: 'browser::stream::stop', args: { session_id: '$session', viewer_id: '$viewer' } },
  },
  pull: {
    fn: 'browser::frame',
    args: { session_id: '$session', viewer_id: '$viewer', since_frame: '$seq', wait_ms: 10000 },
    window: 2,
  },
  frames: { fn: 'browser::on-frame-event', args: { session_id: '$session' } },
  seed: { fn: 'browser::frame', args: { session_id: '$session', since_frame: '$seq' } },
  start: {
    fn: 'browser::screencast::start',
    args: { session_id: '$session', viewer_id: '$viewer', lease_ms: 20000, scale: '$scale' },
    renewMs: 6000,
  },
  stop: { fn: 'browser::screencast::stop', args: { session_id: '$session', viewer_id: '$viewer' } },
  resize: {
    fn: 'browser::resize',
    args: {
      by: 'person',
      session_id: '$session',
      width: '$w',
      height: '$h',
      device_scale_factor: '$dpr',
      mobile: '$mobile',
      fit: true,
    },
    debounceMs: 180,
    minChangeDp: 4,
  },
  field: {
    events: { fn: 'browser::on-field-event', args: { session_id: '$session' } },
    read: { fn: 'browser::field::get', args: { session_id: '$session', viewer_id: '$viewer' } },
    edit: {
      fn: 'browser::field::edit',
      args: { by: 'person', session_id: '$session', viewer_id: '$viewer', field: '$field', secret_edits: '$edits' },
    },
    step: {
      fn: 'browser::field::step',
      args: { by: 'person', session_id: '$session', viewer_id: '$viewer', field: '$field', step: '$step' },
    },
  },
  ask: {
    events: { fn: 'browser::on-ask-event', args: { session_id: '$session' } },
    read: { fn: 'browser::ask::get', args: { by: 'person', session_id: '$session' } },
    answer: {
      fn: 'browser::ask::answer',
      args: { by: 'person', session_id: '$session', ask_id: '$ask', secret_answer: '$answer' },
    },
    file: {
      fn: 'browser::ask::file',
      args: { by: 'person', session_id: '$session', ask_id: '$ask', secret_file: '$file' },
    },
  },
  input: {
    fn: 'browser::act',
    tap: {
      by: 'person',
      session_id: '$session',
      action: 'click',
      x: '$x',
      y: '$y',
      button: 'left',
      click_count: '$count',
      ghost_cursor: false,
    },
    scroll: {
      by: 'person',
      session_id: '$session',
      action: 'scroll',
      x: '$x',
      y: '$y',
      delta_x: '$dx',
      delta_y: '$dy',
      ghost_cursor: false,
    },
    type: { by: 'person', session_id: '$session', action: 'type', text: '$text', ghost_cursor: false },
    key: { by: 'person', session_id: '$session', action: 'press', key: '$key', ghost_cursor: false },
  },
}

async function opened(id = 't1', options: Parameters<typeof start>[0] = {}) {
  const started = await start({ tabs: TABS, ...options })
  await openTab(started.host, id)
  return started
}

const loading = (host: TestHost) => host.find('loading').props?.visible !== false

/** What the line under the page says, and what of its kind it is. */
function line(host: TestHost, tag: string) {
  expect(exists(host, tag)).toBe(true)
  return { title: host.find('line-title').props?.text, sub: host.findAll('line-sub')[0]?.props?.text }
}

/** An address as the bar shows it: the Dock has room for its site alone. */
const pill = (grid: boolean, address: string) => (grid ? address.split('/')[0] : address)

eachApp('the live view', ({ grid }) => {
  it('opens the tab in a RemoteScreen with the browser wire, as a phone', async () => {
    const { host } = await opened('t1')
    const screen = host.find('screen').props ?? {}
    expect(screen).toMatchObject({ session: 't1', placeholder: 'Loading…' })
    // The Dock's foot is not the page's.
    expect(screen.foot).toBe(grid ? 64 : undefined)
    expect(screen.wire).toEqual(WIRE)
    expect(screen.mobile ?? true).toBe(true)
    expect(screen.mode ?? 'interact').toBe('interact')
    expect(screen.enabled ?? true).toBe(true)
    expect(screen.keyboard ?? false).toBe(false)
    expect(screen.events).toEqual(['longPress', 'frame', 'error', 'keyboard', 'ready', ...(grid ? ['drag'] : [])])
    if (grid) expect(host.find('address').props?.text).toBe('example.com')
    else {
      expect(host.find('tab').props).toMatchObject({
        title: 'Example Domain',
        subtitle: 'example.com',
        subtitleMono: true,
      })
    }
    // The page's zoom is read when the tab is awake.
    expect(callsOf(host, 'browser::zoom')).toEqual([{ session_id: 't1', action: 'read' }])
  })

  it('a sleeping tab says it is waking; a read-only one is only watched', async () => {
    const { host } = await start({
      tabs: [...TABS, { session_id: 'ro', url: 'https://docs.example/', title: 'Docs', read_only: true }],
      ui: choose(null),
    })
    await openTab(host, 't2')
    expect(host.find('screen').props).toMatchObject({ session: 't2', placeholder: 'Waking the tab…' })
    expect(callsOf(host, 'browser::zoom')).toEqual([])
    await openTab(host, 'ro')
    expect(host.find('screen').props).toMatchObject({ session: 'ro', mode: 'view' })
    if (!grid) return expect(host.find('keyboard').props?.visible).toBe(false)
    await host.press('tab-menu')
    expect(exists(host, 'more-zoom')).toBe(true)
    for (const tag of ['more-type', 'more-phone']) expect(exists(host, tag)).toBe(false)
  })

  it('a stopped live view says why, and Retry turns it off and on', async () => {
    const { host } = await opened('t1')
    await host.emit('screen', 'error', ['the screencast could not start'])
    expect(line(host, 'view-error')).toEqual({
      title: 'The live view stopped',
      sub: 'the screencast could not start',
    })
    await host.press('view-retry')
    expect(host.find('screen').props?.enabled).toBe(false)
    await host.tick(100)
    expect(host.find('screen').props?.enabled).toBe(true)
    expect(exists(host, 'view-error')).toBe(false)
  })

  it('the page keyboard: its button, the view closing it, the bar out of its way under a page', async () => {
    const { host } = await opened('t1', { ui: choose('Type into the page') })
    if (grid) await menu(host, 'Type into the page')
    else await host.press('keyboard')
    expect(host.find('screen').props?.keyboard).toBe(true)
    // Over the page, the bar is behind the keyboard, as the page's foot is.
    expect(host.find('bars').props?.visible ?? true).toBe(grid)
    await host.emit('screen', 'keyboard', [false])
    expect(host.find('screen').props?.keyboard).toBe(false)
    expect(host.find('bars').props?.visible ?? true).toBe(true)
  })

  it('a long press on the page: right-click, type here, copy the URL', async () => {
    const { host } = await opened('t1', { ui: choose('Right-click here', 'Type here', 'Copy the address') })
    await host.emit('screen', 'longPress', [120, 340])
    expect(host.menus.at(-1)).toMatchObject({
      actions: [{ label: 'Right-click here' }, { label: 'Type here' }, { label: 'Copy the address' }],
    })
    expect(callsOf(host, 'browser::act')).toEqual([
      { session_id: 't1', action: 'click', x: 120, y: 340, button: 'right' },
    ])
    await host.emit('screen', 'longPress', [10, 20])
    expect(callsOf(host, 'browser::act').at(-1)).toEqual({
      session_id: 't1',
      action: 'click',
      x: 10,
      y: 20,
      button: 'left',
    })
    expect(host.find('screen').props?.keyboard).toBe(true)
    await host.emit('screen', 'longPress', [10, 20])
    expect(host.clipboard).toEqual(['https://example.com/'])
  })
})

eachApp('the address bar', ({ grid }) => {
  it('shows the address without its scheme, with the lock on https', async () => {
    const { host } = await opened('t1')
    expect(host.find('address').props).toMatchObject({ text: pill(grid, 'example.com/'), icon: 'lock' })
    expect(host.findAll('address-field')).toEqual([])
  })

  it('submitting navigates with the bar shown until the page loads', async () => {
    const { host, fake } = await opened('t1')
    fake.hold('browser::navigate')
    await host.press('address')
    expect(host.find('address-field').props).toMatchObject({ value: 'https://example.com/', autofocus: true })
    await host.type('address-field', 'iii.dev/docs')
    await host.submit('address-field')
    expect(callsOf(host, 'browser::navigate')).toEqual([{ session_id: 't1', url: 'https://iii.dev/docs' }])
    const call = host.requests.find((r) => r.args.fn === 'browser::navigate')
    expect(call?.args.timeoutMs).toBe(45_000)
    expect(loading(host)).toBe(true)
    expect(host.find('address').props?.text).toBe(pill(grid, 'iii.dev/docs'))
    fake.release('browser::navigate')
    await host.settle()
    expect(loading(host)).toBe(false)
    if (!grid) expect(host.find('tab').props).toMatchObject({ title: 'Loaded page', subtitle: 'iii.dev' })
  })

  it('reads an address as the web bar does (a local host gets http, the rest https), and words as a search', async () => {
    const { host } = await opened('t1')
    for (const [typed, url] of [
      ['localhost:3000/app', 'http://localhost:3000/app'],
      ['192.168.1.20', 'http://192.168.1.20'],
      ['HTTPS://Example.org/A', 'HTTPS://Example.org/A'],
      ['  example.org ', 'https://example.org'],
      ['shop.acme.example:8080', 'https://shop.acme.example:8080'],
      ['desk lamp & shade', 'https://duckduckgo.com/?q=desk%20lamp%20%26%20shade'],
      ['lamp', 'https://duckduckgo.com/?q=lamp'],
    ]) {
      await host.press('address')
      await host.type('address-field', typed)
      await host.press('address-go')
      expect(callsOf(host, 'browser::navigate').at(-1)?.url).toBe(url)
    }
  })

  it('opens web addresses only (D10): any other scheme is refused in words, before the worker', async () => {
    const { host } = await opened('t1')
    for (const typed of ['ftp://files.example/x', 'file:///etc/hosts', 'about:blank', 'view-source:https://a.b']) {
      await host.press('address')
      await host.type('address-field', typed)
      await host.press('address-go')
      expect(host.toasts.at(-1)).toEqual({ text: 'Only web addresses open here', kind: 'error' })
      expect(exists(host, 'address')).toBe(true)
    }
    expect(callsOf(host, 'browser::navigate')).toEqual([])
    expect(host.find('address').props?.text).toBe(pill(grid, 'example.com/'))
  })

  it('sends nothing of what is typed before the person goes', async () => {
    const { host } = await opened('t1')
    await host.press('address')
    const before = host.requests.length
    await host.type('address-field', 'desk')
    await host.type('address-field', 'desk lamp')
    await host.tick(5000)
    expect(host.requests.length).toBe(before)
  })

  it('Cancel, or the field losing focus, goes back to the pill without navigating', async () => {
    const { host } = await opened('t1')
    await host.press('address')
    await host.type('address-field', 'half typed')
    await host.press('address-cancel')
    expect(exists(host, 'address-field')).toBe(false)
    await host.press('address')
    await host.emit('address-field', 'focus', [true])
    await host.emit('address-field', 'focus', [false])
    await host.tick(250)
    expect(exists(host, 'address-field')).toBe(false)
    expect(callsOf(host, 'browser::navigate')).toEqual([])
  })

  it('a page that does not load shows a panel with Retry', async () => {
    const fake = new FakeBrowser(TABS)
    let fail = true
    fake.overrides['browser::navigate'] = (p) =>
      fail
        ? { ok: false, url: 'chrome-error://chromewebdata/', error: 'net::ERR_NAME_NOT_RESOLVED', timed_out: false }
        : { ok: true, url: p.url, title: 'Back up' }
    const { host } = await opened('t1', { fake })
    await host.press('address')
    await host.type('address-field', 'nope.invalid')
    await host.submit('address-field')
    expect(line(host, 'load-error')).toEqual({
      title: "Couldn't load nope.invalid",
      sub: 'net::ERR_NAME_NOT_RESOLVED',
    })
    expect(host.find('address').props?.text).toBe('nope.invalid')
    fail = false
    await host.press('load-retry')
    expect(callsOf(host, 'browser::navigate').map((p) => p.url)).toEqual([
      'https://nope.invalid',
      'https://nope.invalid',
    ])
    expect(exists(host, 'load-error')).toBe(false)
    if (!grid) expect(host.find('tab').props?.title).toBe('Back up')
  })

  it('a page that did not load can be put aside', async () => {
    const fake = new FakeBrowser(TABS)
    fake.overrides['browser::navigate'] = (p) => ({ ok: false, url: p.url, error: 'net::ERR_ABORTED' })
    const { host } = await opened('t1', { fake })
    await host.press('address')
    await host.type('address-field', 'nope.invalid')
    await host.submit('address-field')
    await host.press('load-dismiss')
    expect(exists(host, 'load-error')).toBe(false)
  })

  it('an address the worker refuses (origin policy) is a toast in words', async () => {
    const fake = new FakeBrowser(TABS)
    fake.overrides['browser::navigate'] = () => {
      throw Object.assign(new Error("origin 'https://blocked.example' is denied by origin_policies"), {
        code: 'invocation_failed',
      })
    }
    const { host } = await opened('t1', { fake })
    await host.press('address')
    await host.type('address-field', 'blocked.example')
    await host.submit('address-field')
    expect(host.toasts.at(-1)).toEqual({
      text: "origin 'https://blocked.example' is denied by origin_policies",
      kind: 'error',
    })
    expect(host.find('address').props?.text).toBe(pill(grid, 'example.com/'))
    expect(loading(host)).toBe(false)
  })

  it('back and forward wait as a spinner; nothing to move to says so', async () => {
    const fake = new FakeBrowser(TABS)
    const { host } = await opened('t1', { fake, ui: always('Forward') })
    const forward = () => (grid ? menu(host, 'Forward') : host.press('forward'))
    fake.hold('browser::history')
    await host.press('back')
    expect(exists(host, 'back')).toBe(false)
    expect(exists(host, 'back-busy')).toBe(true)
    if (!grid) expect(host.find('forward').props?.enabled).toBe(false)
    fake.release('browser::history', { ok: true, url: 'https://example.com/', moved: false })
    await host.settle()
    expect(exists(host, 'back')).toBe(true)
    expect(host.toasts.at(-1)).toEqual({ text: 'No earlier page', kind: 'info' })
    fake.overrides['browser::history'] = () => ({ ok: true, url: 'https://example.com/', moved: false })
    await forward()
    expect(host.toasts.at(-1)).toEqual({ text: 'No later page', kind: 'info' })
    fake.overrides['browser::history'] = () => ({ ok: true, url: 'https://example.com/next', moved: true })
    await forward()
    expect(host.toasts).toHaveLength(2)
    expect(host.find('address').props?.text).toBe(pill(grid, 'example.com/next'))
    expect(callsOf(host, 'browser::history').map((p) => p.action)).toEqual(['back', 'forward', 'forward'])
  })

  it('a navigate or a history move the engine never answers gives up, and the bar recovers', async () => {
    const { host, fake } = await opened('t1')
    fake.hold('browser::history')
    await host.press('back')
    expect(exists(host, 'back-busy')).toBe(true)
    await host.tick(45_000)
    expect(exists(host, 'back')).toBe(true)
    expect(host.find('back').props?.enabled ?? true).toBe(true)
    expect(host.toasts.at(-1)).toEqual({ text: "The engine didn't answer in time", kind: 'error' })

    fake.hold('browser::navigate')
    await host.press('address')
    await host.type('address-field', 'slow.example')
    await host.submit('address-field')
    expect(loading(host)).toBe(true)
    await host.tick(45_000)
    expect(loading(host)).toBe(false)
    expect(host.toasts.at(-1)).toEqual({ text: "The engine didn't answer in time", kind: 'error' })
    // The late answers change nothing.
    fake.release('browser::history')
    fake.release('browser::navigate')
    await host.settle()
    expect(host.failed).toBeNull()
    const timeouts = host.requests.filter((r) => r.method === 'call').map((r) => r.args.timeoutMs)
    expect(timeouts.every((t) => typeof t === 'number')).toBe(true)
  })

  it('goes with the page as the window is folded and unfolded, keeping a half-typed address', async () => {
    const { host } = await opened('t1')
    await host.press('address')
    await host.type('address-field', 'half typed')
    const field = host.find('address-field').id
    const screen = host.find('screen').id
    for (const windowClass of ['wide', 'compact', 'wide'] as const) {
      const from = host.ops.length
      await host.env({ windowClass })
      expect(host.findAll('address-field')).toHaveLength(1)
      expect(host.find('address-field')).toMatchObject({ id: field, props: { value: 'half typed' } })
      // The page is the same one: its picture doesn't begin again.
      expect(host.find('screen').id).toBe(screen)
      const destroyed = host.ops.slice(from).filter((e) => e[0] === 6)
      expect(destroyed.flat()).not.toContain(field)
      if (!grid) expect((host.find('bars-top').slots?.children ?? []).length).toBe(windowClass === 'wide' ? 1 : 0)
    }
  })
})

eachApp('loading without a loading event', ({ grid }) => {
  it('a navigation the page made shows the bar until the next title, or 3 s', async () => {
    const { host } = await opened('t1')
    expect(loading(host)).toBe(false)
    await host.emitObserved('browser::on-navigated', {
      session_id: 't1',
      url: 'https://example.com/clicked',
      timestamp: 1,
    })
    expect(loading(host)).toBe(true)
    expect(host.find('address').props?.text).toBe(pill(grid, 'example.com/clicked'))
    await host.emitObserved('browser::on-session-updated', {
      session_id: 't1',
      active: true,
      url: 'https://example.com/clicked',
      title: 'Clicked',
      timestamp: 2,
    })
    expect(loading(host)).toBe(false)
    if (!grid) expect(host.find('tab').props?.title).toBe('Clicked')

    await host.emitObserved('browser::on-navigated', {
      session_id: 't1',
      url: 'https://example.com/again',
      timestamp: 3,
    })
    expect(loading(host)).toBe(true)
    await host.tick(2999)
    expect(loading(host)).toBe(true)
    await host.tick(1)
    expect(loading(host)).toBe(false)
  })

  it('another tab navigating does not show the bar', async () => {
    const { host } = await opened('t1')
    await host.emitObserved('browser::on-navigated', { session_id: 't3', url: 'https://github.com/', timestamp: 1 })
    expect(loading(host)).toBe(false)
  })
})

eachApp('the mobile user agent (design §9.3)', () => {
  it('reloads once when the host says the resize changed the mode', async () => {
    const { host } = await opened('t1')
    await host.emit('screen', 'frame', [412, 780, true])
    expect(callsOf(host, 'browser::history')).toEqual([{ session_id: 't1', action: 'reload' }])
    await host.emit('screen', 'frame', [412, 700, false])
    expect(callsOf(host, 'browser::history')).toHaveLength(1)
  })

  it('without that word, reloads a waking tab once its frames narrow to the view', async () => {
    const { host } = await opened('t2')
    await host.emit('screen', 'frame', [1280, 800])
    expect(callsOf(host, 'browser::history')).toEqual([])
    await host.emit('screen', 'frame', [412, 780])
    expect(callsOf(host, 'browser::history')).toEqual([{ session_id: 't2', action: 'reload' }])
    await host.emit('screen', 'frame', [400, 780])
    expect(callsOf(host, 'browser::history')).toHaveLength(1)
  })

  it('never reloads the page of an agent for being looked at: what it wrote there would go', async () => {
    const conversation = { id: 'c1', name: 'Checkout redesign' }
    const tabs: FakeTab[] = [
      ...TABS,
      { session_id: 'has', url: 'https://shop.acme.example/checkout', holder: { kind: 'agent', conversation } },
      { session_id: 'asks', url: 'https://admin.acme.example/', holder: { kind: 'asked', conversation } },
      { session_id: 'did', url: 'https://shop.acme.example/pay', conversation, holder: null },
      { session_id: 'slept', url: 'https://shop.acme.example/lamp', conversation, active: false },
      { session_id: 'came', url: 'https://shop.acme.example/desk', conversation, active: false },
      {
        session_id: 'dozed',
        url: 'https://shop.acme.example/size',
        conversation,
        active: false,
        holder: { kind: 'agent', conversation },
      },
    ]
    const { host } = await start({ tabs })
    for (const id of ['has', 'asks', 'did']) {
      await openTab(host, id)
      await host.emit('screen', 'frame', [412, 780, true])
      expect(callsOf(host, 'browser::history')).toEqual([])
    }
    // Nor one that slept while an agent had it: it may have gone on there by now.
    await openTab(host, 'dozed')
    await host.emit('screen', 'frame', [412, 780, true])
    expect(callsOf(host, 'browser::history')).toEqual([])
    // And once that agent is gone, what it did there is still not loaded away.
    await host.emitObserved('browser::on-session-updated', {
      session_id: 'dozed',
      active: true,
      holder: null,
      timestamp: 1,
    })
    await host.emit('screen', 'frame', [780, 412, true])
    expect(callsOf(host, 'browser::history')).toEqual([])
    // Nor one that an agent came to and left while its first picture was on the way.
    await openTab(host, 'came')
    for (const holder of [{ kind: 'agent', conversation, since: 1 }, null])
      await host.emitObserved('browser::on-session-updated', { session_id: 'came', active: true, holder, timestamp: 1 })
    await host.emit('screen', 'frame', [412, 780, true])
    expect(callsOf(host, 'browser::history')).toEqual([])
    // One that slept loads its page anew: nothing is there to lose.
    await openTab(host, 'slept')
    await host.emit('screen', 'frame', [412, 780, true])
    expect(callsOf(host, 'browser::history')).toEqual([{ session_id: 'slept', action: 'reload' }])
    // Once it has its size, what an agent does there counts again.
    await host.emit('screen', 'frame', [412, 780, true])
    expect(callsOf(host, 'browser::history')).toHaveLength(1)
  })

  it('a new tab goes to its address once it has its size, so its page loads once', async () => {
    const { host } = await start({ tabs: TABS })
    await host.press('new-tab')
    await host.type('new-tab-field', 'shop.acme.example')
    await host.submit('new-tab-field')
    expect(callsOf(host, 'browser::navigate')).toEqual([])
    expect(loading(host)).toBe(true)
    await host.emit('screen', 'frame', [412, 780, true])
    expect(callsOf(host, 'browser::navigate')).toEqual([{ session_id: 'n1', url: 'https://shop.acme.example' }])
    expect(callsOf(host, 'browser::history')).toEqual([])
    // Where the iii app doesn't say it, it goes all the same.
    await host.press('new-tab')
    await host.type('new-tab-field', 'admin.acme.example')
    await host.submit('new-tab-field')
    await host.tick(1500)
    expect(callsOf(host, 'browser::navigate')).toHaveLength(2)
  })

  it('nor one that an agent had as it slept, and left before the first picture', async () => {
    const conversation = { id: 'c1', name: 'Checkout redesign' }
    const holder = { kind: 'agent', conversation, since: 1 }
    const TAB: FakeTab = { session_id: 's1', url: 'https://shop.acme.example/checkout', conversation }
    const ways: [string, FakeTab, (host: TestHost, fake: FakeBrowser) => Promise<unknown>][] = [
      ['as it is opened', { ...TAB, active: false, holder }, async () => {}],
      ['as it falls asleep', { ...TAB, holder }, (host) => tell(host, { active: false })],
      [
        'as a list says',
        { ...TAB, active: false },
        async (host, fake) => {
          fake.tabs[0].holder = holder
          await host.emitObserved('browser::on-session-stopped', { session_id: 's9', reason: 'closed', timestamp: 1 })
          await host.tick(150)
        },
      ],
      // A conversation alone has nothing there.
      ['by nobody', { ...TAB, active: false }, async () => {}],
    ]
    const tell = (host: TestHost, now: object) =>
      host.emitObserved('browser::on-session-updated', { session_id: 's1', timestamp: 1, ...now })
    for (const [way, tab, sleeps] of ways) {
      const fake = new FakeBrowser([tab])
      const { host } = await start({ fake })
      // What the app knew as it opened the tab: no list tells it of the agent again.
      if (way !== 'as a list says') fake.hold('browser::sessions::list')
      await openTab(host, 's1')
      if (tab.active !== false) await host.emit('screen', 'frame', [412, 780, false])
      await sleeps(host, fake)
      await tell(host, { active: true, holder: null })
      await host.emit('screen', 'frame', [412, 780, true])
      expect([way, callsOf(host, 'browser::history').length]).toEqual([way, way === 'by nobody' ? 1 : 0])
    }
  })

  it('never reloads a blank tab, nor one already the size of the view', async () => {
    const { host } = await start({ tabs: [...TABS, { session_id: 'b', url: 'about:blank' }] })
    await openTab(host, 'b')
    await host.emit('screen', 'frame', [1280, 800])
    await host.emit('screen', 'frame', [412, 780])
    await openTab(host, 't1')
    await host.emit('screen', 'frame', [412, 780])
    expect(callsOf(host, 'browser::history')).toEqual([])
  })
})

eachApp('a mode change during a navigation of the app', () => {
  const reloads = (host: TestHost, id: string) =>
    callsOf(host, 'browser::history').filter((p) => p.session_id === id && p.action === 'reload')

  /** Opens `id` and submits `typed` in the address bar, with the navigate held open. */
  async function navigating(id: string, typed: string, options: Parameters<typeof start>[0] = {}) {
    const started = await opened(id, options)
    started.fake.hold('browser::navigate')
    await started.host.press('address')
    await started.host.type('address-field', typed)
    await started.host.submit('address-field')
    expect(started.fake.waiting('browser::navigate')).toHaveLength(1)
    return started
  }

  it('reloads exactly once, after the navigation settles, however many changes came meanwhile', async () => {
    const { host, fake } = await navigating('t1', 'iii.dev')
    await host.emit('screen', 'frame', [412, 780, true])
    await host.emit('screen', 'frame', [412, 700, true])
    expect(reloads(host, 't1')).toEqual([])
    fake.release('browser::navigate')
    await host.settle()
    expect(reloads(host, 't1')).toHaveLength(1)
    // After the navigate's answer: the page it loaded is the one reloaded.
    const order = host.requests.map((r) => r.args.fn)
    expect(order.lastIndexOf('browser::history')).toBeGreaterThan(order.lastIndexOf('browser::navigate'))
    expect(loading(host)).toBe(false)
    await host.emit('screen', 'frame', [412, 700, false])
    expect(reloads(host, 't1')).toHaveLength(1)
  })

  it('still reloads once when the navigation fails', async () => {
    const { host, fake } = await navigating('t1', 'nope.invalid')
    await host.emit('screen', 'frame', [412, 780, true])
    fake.release('browser::navigate', {
      ok: false,
      url: 'chrome-error://chromewebdata/',
      error: 'net::ERR_NAME_NOT_RESOLVED',
    })
    await host.settle()
    expect(exists(host, 'load-error')).toBe(true)
    expect(reloads(host, 't1')).toHaveLength(1)
  })

  it('reloads at once when the tab is idle', async () => {
    const { host } = await opened('t1')
    await host.emit('screen', 'frame', [412, 780, true])
    expect(reloads(host, 't1')).toHaveLength(1)
  })

  it('never reloads a blank page, even when its navigation was refused', async () => {
    const fake = new FakeBrowser([{ session_id: 'b', url: 'about:blank' }])
    const { host } = await start({ fake })
    await openTab(host, 'b')
    await host.emit('screen', 'frame', [412, 780, true])
    expect(reloads(host, 'b')).toEqual([])

    fake.hold('browser::navigate')
    await host.press('address')
    await host.type('address-field', 'blocked.example')
    await host.submit('address-field')
    await host.emit('screen', 'frame', [412, 780, true])
    fake.waiting('browser::navigate')[0].reject(new Error("origin 'https://blocked.example' is denied"))
    await host.settle()
    expect(host.toasts.at(-1)).toEqual({ text: "origin 'https://blocked.example' is denied", kind: 'error' })
    expect(host.find('address').props?.text).toBe('Search or type an address')
    expect(reloads(host, 'b')).toEqual([])
  })

  it('drops the reload when the tab closes before the navigation settles', async () => {
    const { host, fake } = await navigating('t1', 'iii.dev')
    await host.emit('screen', 'frame', [412, 780, true])
    await crossTab(host, 't1')
    fake.release('browser::navigate')
    await host.settle()
    expect(reloads(host, 't1')).toEqual([])
  })

  it('drops it too when the tab is stopped elsewhere meanwhile', async () => {
    const { host, fake } = await navigating('t1', 'iii.dev')
    await host.emit('screen', 'frame', [412, 780, true])
    await host.emitObserved('browser::on-session-stopped', { session_id: 't1', reason: 'crashed', timestamp: 1 })
    fake.release('browser::navigate')
    await host.settle()
    expect(reloads(host, 't1')).toEqual([])
  })
})

eachApp('the page menu', ({ grid }) => {
  const MENU = [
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
  ]

  it('lists the v0 actions, the zoom level as a hint', async () => {
    const { host } = await opened('t1', { ui: choose(null) })
    await host.press('tab-menu')
    if (grid) {
      expect(host.menus).toEqual([])
      expect(props(host, 'more').open).toBe(true)
      expect(props(host, 'more-title').text).toBe('Example Domain')
      expect(props(host, 'zoom-reset').text).toBe('100%')
      const titles = host.findAll({ type: 'ListRow' }).map((n) => n.props?.title)
      expect(titles).toEqual([
        'What went wrong',
        'Where this tab was',
        'Forward',
        'Show the site as',
        'Zoom',
        'Type into the page',
        'Open in browser',
        'Forget this site',
        'Close tab',
      ])
      for (const tag of ['reload', 'find', 'picture', 'record', 'copy', 'share']) {
        expect(exists(host, `more-${tag}`)).toBe(true)
      }
      return
    }
    const listed = host.menus.at(-1) as {
      title: string
      actions: { label: string; hint?: string; destructive?: boolean }[]
    }
    expect(listed.title).toBe('Example Domain')
    expect(listed.actions.map((a) => a.label)).toEqual(MENU)
    expect(listed.actions.find((a) => a.label === 'Actual size')?.hint).toBe('100%')
    expect(listed.actions.filter((a) => a.destructive).map((a) => a.label)).toEqual(['Forget this site…'])
  })

  it('zooms, and applies the zoom again after each navigation', async () => {
    const { host } = await opened('t1', { ui: choose('Zoom in', 'Zoom in', null, 'Actual size') })
    await menu(host, 'Zoom in')
    await menu(host, 'Zoom in')
    await host.press('tab-menu')
    if (grid) expect(props(host, 'zoom-reset').text).toBe('125%')
    else {
      const { actions } = host.menus.at(-1) as { actions: { label: string; hint?: string }[] }
      expect(actions.find((a) => a.label === 'Actual size')?.hint).toBe('125%')
    }
    await host.emitObserved('browser::on-navigated', { session_id: 't1', url: 'https://example.com/b', timestamp: 1 })
    expect(callsOf(host, 'browser::zoom').at(-1)).toEqual({ session_id: 't1', action: 'set', level: 125 })
    await menu(host, 'Actual size')
    expect(callsOf(host, 'browser::zoom').at(-1)).toEqual({ session_id: 't1', action: 'reset' })
    const before = callsOf(host, 'browser::zoom').length
    await host.emitObserved('browser::on-navigated', { session_id: 't1', url: 'https://example.com/c', timestamp: 2 })
    expect(callsOf(host, 'browser::zoom')).toHaveLength(before)
  })

  it('find in page takes the bar: search after a pause, next, previous, close', async () => {
    const { host } = await opened('t1', { ui: choose('Find in page') })
    await menu(host, 'Find in page')
    expect(exists(host, 'address-bar')).toBe(false)
    expect(host.find('find-field').props).toMatchObject({ autofocus: true, keyboard: 'search' })
    await host.type('find-field', 'domain')
    expect(callsOf(host, 'browser::find-in-page')).toEqual([])
    await host.tick(300)
    expect(callsOf(host, 'browser::find-in-page')).toEqual([{ session_id: 't1', query: 'domain', action: 'search' }])
    expect(host.find('find-count').props?.text).toBe('1/3')
    await host.press('find-next')
    expect(host.find('find-count').props?.text).toBe('2/3')
    await host.press('find-previous')
    expect(callsOf(host, 'browser::find-in-page').at(-1)?.action).toBe('previous')
    await host.press('find-close')
    expect(callsOf(host, 'browser::find-in-page').at(-1)).toEqual({ session_id: 't1', query: '', action: 'close' })
    expect(exists(host, 'address-bar')).toBe(true)
  })

  it('a screenshot is shared or saved to Downloads', async () => {
    const { host } = await opened('t1', { ui: choose('Picture', 'Share', 'Picture', 'Save to Downloads') })
    await menu(host, 'Picture')
    expect(callsOf(host, 'browser::screenshot')).toEqual([{ session_id: 't1', format: 'png' }])
    expect(host.menus.at(-1)).toMatchObject({
      title: 'Picture',
      actions: [{ label: 'Share' }, { label: 'Save to Downloads' }],
    })
    expect(host.shared.at(-1)).toMatchObject({ data: 'iVBORw0KGgo=', mime: 'image/png' })
    expect(String((host.shared.at(-1) as { filename: string }).filename)).toMatch(
      /^screenshot-example\.com-\d{8}-\d{6}\.png$/,
    )
    await menu(host, 'Picture')
    expect(host.saved).toHaveLength(1)
    expect(host.toasts.at(-1)?.text).toMatch(/^Saved to Downloads\/iii\/screenshot-example\.com-/)
  })

  it.each([
    ['cancelled', []],
    ['failed', ['The disk is full']],
  ])('a picture that the person gives up saving is nothing that happened, a failed one is told: %s', async (code, says) => {
    const { host } = await opened('t1', { ui: choose('Picture', 'Save to Downloads') })
    // The iii app asks where to; it answers with this in place of a path.
    host.saved.push = () => {
      void host.fail(host.requests.at(-1)?.reqId as number, code, 'The disk is full')
      return 0
    }
    await menu(host, 'Picture')
    expect(host.requests.some((r) => r.method === 'saveFile')).toBe(true)
    expect(host.toasts.map((t) => t.text)).toEqual(says)
  })

  it('a picture that is there after the person went elsewhere opens nothing over that', async () => {
    const { host, fake } = await opened('t1', { ui: choose('Picture', 'Console', 'Picture', 'Share') })
    fake.hold('browser::screenshot')
    await menu(host, 'Picture')
    await menu(host, 'Console')
    const menus = host.menus.length
    await fake.release('browser::screenshot')
    await host.settle()
    expect(host.menus).toHaveLength(menus)
    expect(host.toasts.at(-1)?.text).toBe('You left the page before its picture was there')
    await host.back()
    await menu(host, 'Picture')
    expect(host.shared).toHaveLength(1)
  })

  it('no other site is forgotten than the one that was asked about', async () => {
    let meanwhile: () => unknown = () => {}
    const confirm = async () => {
      await meanwhile()
      return true
    }
    const { host } = await opened('t1', { ui: { ...always('Forget this site…'), confirm } })
    const goes = (url: string) => () =>
      host.emitObserved('browser::on-navigated', { session_id: 't1', url, timestamp: 1 })
    meanwhile = goes('https://paylane.example/')
    await menu(host, 'Forget this site…')
    expect(callsOf(host, 'browser::clear-data')).toEqual([])
    expect(host.toasts.at(-1)?.text).toBe('The page changed meanwhile')
    // Another page of the same site is what was asked about.
    meanwhile = goes('https://paylane.example/docs')
    await menu(host, 'Forget this site…')
    expect(callsOf(host, 'browser::clear-data')).toHaveLength(1)
  })

  it('clearing site data asks first (destructive), then reloads', async () => {
    let ok = false
    const { host } = await opened('t1', { ui: { ...always('Forget this site…'), confirm: () => ok } })
    await menu(host, 'Forget this site…')
    expect(host.dialogs.at(-1)).toEqual({
      kind: 'confirm',
      title: 'Forget example.com?',
      message: 'Its cookies, its cache and its storage go, and so does your sign-in there.',
      confirm: 'Forget',
      destructive: true,
    })
    expect(callsOf(host, 'browser::clear-data')).toEqual([])
    ok = true
    await menu(host, 'Forget this site…')
    expect(callsOf(host, 'browser::clear-data')).toEqual([
      { session_id: 't1', cookies: true, cache: true, storage: true },
    ])
    expect(host.toasts.at(-1)?.text).toBe('Forgot its cookies, cache, storage')
    expect(callsOf(host, 'browser::history')).toEqual([{ session_id: 't1', action: 'reload' }])
  })

  it('copies, shares and opens the URL outside; a blank page has nothing to open', async () => {
    const { host } = await opened('t1', { ui: choose('Copy the address', 'Share the address', 'Open in browser') })
    await menu(host, 'Copy the address')
    await menu(host, 'Share the address')
    await menu(host, 'Open in browser')
    expect(host.clipboard).toEqual(['https://example.com/'])
    expect(host.shared).toEqual([{ text: 'https://example.com/', title: 'Example Domain' }])
    expect(host.opened).toEqual(['https://example.com/'])

    const blank = await start({ tabs: [{ session_id: 'b', url: 'about:blank' }], ui: choose('Open in browser') })
    await openTab(blank.host, 'b')
    await menu(blank.host, 'Open in browser')
    expect(blank.host.opened).toEqual([])
    expect(blank.host.toasts.at(-1)?.text).toBe("This page can't open outside the engine's browser")
  })

  it('Console, Network and History open as cards of the tab; a visit picked navigates', async () => {
    const { host, fake } = await opened('t1', { ui: choose('Console', 'Network', 'Where this tab was') })
    await menu(host, 'Console')
    expect(host.deck.at(-1)).toMatchObject({ name: 'console', params: { session: 't1' } })
    await host.back()
    await menu(host, 'Network')
    expect(host.deck.at(-1)).toMatchObject({ name: 'network', params: { session: 't1' } })
    await host.back()
    fake.visits = [{ url: 'https://example.com/old', title: 'Old', timestamp: 1 }]
    await menu(host, 'Where this tab was')
    expect(host.deck.at(-1)).toMatchObject({ name: 'history', params: { session: 't1' } })
    await host.itemPress('history-list', '1|https://example.com/old')
    expect(host.deck.map((c) => c.name)).toEqual(['root'])
    expect(callsOf(host, 'browser::navigate')).toEqual([{ session_id: 't1', url: 'https://example.com/old' }])
  })

  it('Close tab closes it and opens the next that is awake', async () => {
    const { host } = await opened('t1', { ui: choose('Close tab') })
    await menu(host, 'Close tab')
    expect(callsOf(host, 'browser::sessions::stop')).toEqual([{ session_id: 't1' }])
    expect(host.find('screen').props?.session).toBe('t3')
  })
})

eachApp('handoff and closed tabs', () => {
  it('a handoff for the open tab shows the banner until I’m done or resolved', async () => {
    const { host } = await opened('t1')
    expect(subsOf(host, 'browser::on-handoff-requested')).toEqual([tabObserver('t1')])
    expect(subsOf(host, 'browser::on-handoff-resolved')).toEqual([tabObserver('t1')])
    await host.emitObserved('browser::on-handoff-requested', {
      session_id: 't1',
      handoff_id: 'h1',
      instructions: 'Sign in, then tap I’m done.',
      timestamp: 1,
    })
    expect(line(host, 'handoff')).toEqual({ title: 'Sign in, then tap I’m done.', sub: 'An agent waits for you' })
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toEqual([{ session_id: 't1', handoff_id: 'h1' }])
    expect(exists(host, 'handoff')).toBe(false)

    await host.emitObserved('browser::on-handoff-requested', {
      session_id: 't1',
      handoff_id: 'h2',
      instructions: 'Solve it',
    })
    expect(exists(host, 'handoff')).toBe(true)
    await host.emitObserved('browser::on-handoff-resolved', { session_id: 't1', handoff_id: 'h2', via: 'page' })
    expect(exists(host, 'handoff')).toBe(false)
  })

  it('a handoff requested before the tab was opened shows, with the words asked for', async () => {
    const fake = new FakeBrowser([
      {
        ...TABS[0],
        handoffs: [{ handoff_id: 'h1', instructions: 'Sign in here', confirm_label: 'I’m signed in', timestamp: 1 }],
      },
    ])
    const { host } = await opened('t1', { fake })
    expect(line(host, 'handoff').title).toBe('Sign in here')
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toEqual([{ session_id: 't1', handoff_id: 'h1' }])
  })

  it('a handoff asked or ended while only the list was on screen is right once the tab opens', async () => {
    const { host, fake } = await start({ tabs: TABS })
    // Asked after the list was read: no event of it reaches the list screen.
    fake.tabs[0].handoffs = [
      { handoff_id: 'h1', instructions: 'Sign in here', confirm_label: 'Continue', timestamp: 1 },
    ]
    await openTab(host, 't1')
    await host.settle()
    expect(line(host, 'handoff').title).toBe('Sign in here')
    // Over by the time the tab opens again.
    await host.emit('tabs-split', 'dismiss')
    fake.tabs[0].handoffs = []
    await openTab(host, 't1')
    await host.settle()
    expect(exists(host, 'handoff')).toBe(false)
  })

  it('a double tap answers one handoff, not the next one too', async () => {
    const { host } = await opened('t1')
    for (const id of ['h1', 'h2'])
      await host.emitObserved('browser::on-handoff-requested', { session_id: 't1', handoff_id: id, instructions: id })
    await host.press('handoff-done')
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toEqual([{ session_id: 't1', handoff_id: 'h1' }])
    await host.tick(600)
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toHaveLength(2)
  })

  it('a tap does not answer a handoff that just took the place of one that ended', async () => {
    const { host } = await opened('t1')
    const ask = (id: string) =>
      host.emitObserved('browser::on-handoff-requested', { session_id: 't1', handoff_id: id, instructions: id })
    await ask('h1')
    await host.emitObserved('browser::on-handoff-resolved', { session_id: 't1', handoff_id: 'h1', via: 'timeout' })
    await ask('h2')
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toEqual([])
    await host.tick(600)
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toEqual([{ session_id: 't1', handoff_id: 'h2' }])
  })

  it('the next handoff can be answered after the first one is reported over', async () => {
    const { host } = await opened('t1')
    for (const id of ['h1', 'h2'])
      await host.emitObserved('browser::on-handoff-requested', { session_id: 't1', handoff_id: id, instructions: id })
    await host.press('handoff-done')
    // The queue changes again while the button of h2 is still held back.
    await host.emitObserved('browser::on-handoff-resolved', { session_id: 't1', handoff_id: 'h1', via: 'confirm_call' })
    await host.tick(600)
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toEqual([
      { session_id: 't1', handoff_id: 'h1' },
      { session_id: 't1', handoff_id: 'h2' },
    ])
  })

  it('the next handoff can be answered after a list read that left it unchanged', async () => {
    const ask = (id: string) => ({ handoff_id: id, instructions: id, confirm_label: 'Continue', timestamp: 1 })
    const fake = new FakeBrowser([{ ...TABS[0], handoffs: [ask('h1'), ask('h2')] }])
    const { host } = await opened('t1', { fake })
    fake.tabs[0].handoffs = [ask('h2')]
    await host.press('handoff-done')
    const reads = callsOf(host, 'browser::sessions::list').length
    await host.emitObserved('browser::on-navigated', { session_id: 't1', url: 'https://example.com/', timestamp: 1 })
    await host.tick(300)
    expect(callsOf(host, 'browser::sessions::list').length).toBeGreaterThan(reads)
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toHaveLength(1)
    await host.tick(300)
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toEqual([
      { session_id: 't1', handoff_id: 'h1' },
      { session_id: 't1', handoff_id: 'h2' },
    ])
  })

  it('a list read does not bring back a handoff whose answer is on its way', async () => {
    const asked = [{ handoff_id: 'h1', instructions: 'Sign in here', confirm_label: 'Continue', timestamp: 1 }]
    const fake = new FakeBrowser([{ ...TABS[0], handoffs: asked }])
    const { host } = await opened('t1', { fake })
    fake.hold('browser::handoff::confirm')
    await host.press('handoff-done')
    await host.emitObserved('browser::on-navigated', { session_id: 't1', url: 'https://example.com/', timestamp: 1 })
    await host.tick(200)
    expect(exists(host, 'handoff')).toBe(false)
    // Not delivered: the worker still lists it, and it shows again.
    fake.waiting('browser::handoff::confirm')[0].reject(new Error('offline'))
    await host.settle()
    expect(exists(host, 'handoff')).toBe(true)
  })

  it('a handoff whose answer was not delivered shows again, even when the list cannot be read', async () => {
    const asked = [{ handoff_id: 'h1', instructions: 'Sign in here', confirm_label: 'Continue', timestamp: 1 }]
    const fake = new FakeBrowser([{ ...TABS[0], handoffs: asked }])
    const { host } = await opened('t1', { fake })
    const offline = () => {
      throw new Error('offline')
    }
    fake.overrides['browser::handoff::confirm'] = offline
    fake.overrides['browser::sessions::list'] = offline
    await host.press('handoff-done')
    await host.settle()
    expect(exists(host, 'handoff')).toBe(true)
  })

  it('a list read that began before a handoff does not take it away', async () => {
    const { host, fake } = await opened('t1')
    fake.tabs[0].handoffs = []
    fake.hold('browser::sessions::list')
    await host.emitObserved('browser::on-navigated', { session_id: 't1', url: 'https://example.com/', timestamp: 1 })
    await host.tick(200)
    const stale = { sessions: fake.tabs.map((t) => ({ ...t })) }
    await host.emitObserved('browser::on-handoff-requested', {
      session_id: 't1',
      handoff_id: 'h1',
      instructions: 'Sign in here',
      confirm_label: 'Continue',
      timestamp: 2,
    })
    fake.tabs[0].handoffs = [
      { handoff_id: 'h1', instructions: 'Sign in here', confirm_label: 'Continue', timestamp: 2 },
    ]
    fake.release('browser::sessions::list', stale)
    // The read that follows is out as well: only the stale one has answered.
    fake.hold('browser::sessions::list')
    await host.settle()
    expect(exists(host, 'handoff')).toBe(true)
    expect(fake.waiting('browser::sessions::list')).toHaveLength(1)
    fake.release('browser::sessions::list')
    await host.settle()
    expect(exists(host, 'handoff')).toBe(true)
  })

  it('handoffs are heard only while visible', async () => {
    const { host } = await opened('t1')
    await host.env({ visible: false })
    expect(subsOf(host, 'browser::on-handoff-requested')).toEqual([])
    await host.env({ visible: true })
    expect(subsOf(host, 'browser::on-handoff-requested')).toEqual([tabObserver('t1')])
  })

  it('an incognito tab that closed to make room says so', async () => {
    const { host } = await opened('t1')
    await host.emitObserved('browser::on-session-stopped', { session_id: 't1', reason: 'make_room', timestamp: 1 })
    expect(host.find('tab-closed').props?.title).toBe('This tab was closed (it made room for another profile)')
  })

  it('a tab that stopped while open says so, with Back to tabs', async () => {
    const { host } = await opened('t1')
    await host.emitObserved('browser::on-session-stopped', { session_id: 't1', reason: 'crashed', timestamp: 1 })
    expect(host.find('tab-closed').props?.title).toBe('This tab was closed (it crashed)')
    expect(exists(host, 'screen')).toBe(false)
    expect(shown(host, 'bars')).toBe(false)
    expect(shown(host, 'tab-menu')).toBe(false)
    await host.press('back-to-tabs')
    expect(host.find('tabs-split').props?.showDetail ?? false).toBe(false)
  })

  it('a page that crashed opens again, in a tab of its own', async () => {
    const { host, fake } = await opened('t3')
    fake.tabs = fake.tabs.filter((t) => t.session_id !== 't3')
    await host.emitObserved('browser::on-session-stopped', { session_id: 't3', reason: 'crashed', timestamp: 1 })
    await host.press('open-again')
    // As incognito as the one it was.
    expect(callsOf(host, 'browser::sessions::start')).toEqual([{ incognito: true, preview: false }])
    expect(host.find('screen').props?.session).toBe('n1')
    await host.tick(1500)
    expect(callsOf(host, 'browser::navigate')).toEqual([{ session_id: 'n1', url: 'https://github.com/login' }])
    expect(ids(host)).toContain('n1')
  })
})

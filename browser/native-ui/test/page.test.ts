/** The page of a tab (screens.md §7): the Dock over its foot, who has it, what an agent did, and the states. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import {
  callsOf,
  choose,
  eachApp,
  exists,
  FakeBrowser,
  type FakeTab,
  menu,
  openTab,
  start,
  subsOf,
  tabObserver,
} from './fake'

const NOW = Date.UTC(2026, 11, 12, 14, 3)
const CHECKOUT = { id: 'c1', name: 'Checkout redesign' }
const SHOP: FakeTab = { session_id: 's1', url: 'https://shop.acme.example/checkout', title: 'Where should it go?' }
const DOCS: FakeTab = {
  session_id: 's2',
  url: 'https://paylane.example/docs',
  title: 'Receive a webhook',
  active: false,
  last_used_ms: NOW - 3 * 3_600_000,
}

const step = (id: number, text: string, more: object = {}) => ({
  id,
  rev: id * 10,
  kind: 'write',
  text,
  began: NOW - 60_000 + id * 1000,
  ended: NOW - 59_000 + id * 1000,
  ok: true,
  ...more,
})
const agent = (more: object = {}) => ({ kind: 'agent', conversation: CHECKOUT, since: NOW - 60_000, ...more })

async function opened(tabs: FakeTab[] = [SHOP, DOCS], options: Parameters<typeof start>[0] = {}, id = 's1') {
  const fake = new FakeBrowser(tabs)
  const started = await start({ fake, now: NOW, ...options })
  await openTab(started.host, id)
  return { ...started, fake }
}

const props = (host: TestHost, tag: string) => host.find(tag).props ?? {}
const title = (host: TestHost) => props(host, 'line-title').text
const steps = (host: TestHost) =>
  host.findAll('step').map((row) => (row.slots?.children ?? []).find((n) => n.type === 'Text')?.props?.text)
const updated = (host: TestHost, now: object) =>
  host.emitObserved('browser::on-session-updated', { session_id: 's1', active: true, timestamp: 1, ...now })
const did = (host: TestHost, s: object | null) =>
  host.emitObserved('browser::on-step', { session_id: 's1', step: s as never })

eachApp('who has the page', ({ grid }) => {
  it('an agent that acts there: its newest step, whose it is, and Take over', async () => {
    const { host } = await opened([
      { ...SHOP, holder: agent({ step: step(4, 'Writing in “Postcode”', { ended: null, ok: null }) }) },
    ])
    expect(exists(host, 'agent')).toBe(true)
    expect(title(host)).toBe('Writing in “Postcode”')
    expect(props(host, 'line-sub').text).toBe('Checkout redesign')
    expect(exists(host, 'line-busy')).toBe(true)
    // It ends, under the same id.
    await did(host, step(4, 'Wrote in “Postcode”', { rev: 41 }))
    expect(title(host)).toBe('Wrote in “Postcode”')
    expect(exists(host, 'line-busy')).toBe(false)
  })

  it('only the button takes the page, and Give it back gives it', async () => {
    const { host, fake } = await opened([{ ...SHOP, holder: agent() }])
    // Touching the page asks for nothing of it.
    await host.emit('screen', 'frame', [412, 780, false])
    await host.press('line-title')
    expect(callsOf(host, 'browser::sessions::take')).toEqual([])
    await host.press('take-over')
    expect(callsOf(host, 'browser::sessions::take')).toEqual([
      { session_id: 's1', viewer_id: expect.stringMatching(/^native-ui-/) },
    ])
    expect(title(host)).toBe('You have the page')
    // The answer says it: no read was waited for.
    fake.overrides['browser::sessions::list'] = () => {
      throw new Error('busy')
    }
    await host.press('give-back')
    expect(callsOf(host, 'browser::sessions::give_back')).toEqual([{ session_id: 's1' }])
    expect(exists(host, 'line')).toBe(false)
  })

  it('a page taken and given back from another screen', async () => {
    const { host } = await opened([{ ...SHOP, holder: agent() }])
    await updated(host, { holder: { kind: 'person', conversation: CHECKOUT, since: NOW, viewer_id: 'other' } })
    expect(exists(host, 'mine')).toBe(true)
    await updated(host, { holder: null })
    expect(exists(host, 'line')).toBe(false)
  })

  it('an event without a holder leaves who has it as it was', async () => {
    const { host } = await opened([{ ...SHOP, holder: agent() }])
    await updated(host, { title: 'Checkout' })
    expect(exists(host, 'agent')).toBe(true)
  })

  it('a page only to look at is not taken', async () => {
    const { host } = await opened([{ ...SHOP, read_only: true, holder: agent() }])
    expect(exists(host, 'agent')).toBe(true)
    expect(exists(host, 'take-over')).toBe(false)
  })

  it('taking it when it can’t be is said, and the button comes back', async () => {
    const { host, fake } = await opened([{ ...SHOP, holder: agent() }])
    fake.hold('browser::sessions::take')
    await host.press('take-over')
    expect(props(host, 'take-over').loading).toBe(true)
    fake.waiting('browser::sessions::take')[0].reject(new Error('the tab is closing'))
    await host.settle()
    expect(host.toasts.at(-1)).toEqual({ text: 'the tab is closing', kind: 'error' })
    expect(props(host, 'take-over').loading ?? false).toBe(false)
  })

  it('what an agent asked, with its own button; answered elsewhere, it goes', async () => {
    const request = { handoff_id: 'h1', instructions: 'Sign in to acme admin', confirm_label: 'I’m signed in' }
    const { host } = await opened([
      { ...SHOP, handoffs: [request], holder: { kind: 'asked', conversation: CHECKOUT, since: NOW, request } },
    ])
    expect(title(host)).toBe('Sign in to acme admin')
    expect(props(host, 'line-sub').text).toBe('Checkout redesign waits for you')
    expect(props(host, 'handoff-done')).toMatchObject({ text: 'I’m signed in' })
    if (grid) expect(host.findAll({ type: 'Card' }).at(-1)?.props?.tone).toBe('attention')
    await host.emitObserved('browser::on-handoff-resolved', { session_id: 's1', handoff_id: 'h1' })
    await updated(host, { holder: agent({ step: step(5, 'Pressed “Orders”') }) })
    expect(exists(host, 'handoff')).toBe(false)
    expect(title(host)).toBe('Pressed “Orders”')
  })
})

eachApp('what was asked, and who takes the page', () => {
  const request = { handoff_id: 'h1', instructions: 'Sign in to acme admin', confirm_label: 'I’m signed in' }
  const asked = { kind: 'asked', conversation: CHECKOUT, since: NOW, request }

  it('shows as soon as the holder says it, before what tells of the request itself', async () => {
    const { host, fake } = await opened([{ ...SHOP, holder: agent() }])
    await updated(host, { holder: asked })
    expect(title(host)).toBe('Sign in to acme admin')
    // Then the request comes too: one line, and one button.
    await host.emitObserved('browser::on-handoff-requested', { session_id: 's1', ...request })
    expect(host.findAll('handoff-done')).toHaveLength(1)
    fake.hold('browser::handoff::confirm')
    await host.press('handoff-done')
    expect(callsOf(host, 'browser::handoff::confirm')).toEqual([{ session_id: 's1', handoff_id: 'h1' }])
    // The holder still says it, while it is being answered and after.
    await updated(host, { holder: { ...asked } })
    expect(exists(host, 'handoff')).toBe(false)
    fake.release('browser::handoff::confirm')
    await host.settle()
    await updated(host, { holder: { ...asked } })
    expect(exists(host, 'handoff')).toBe(false)
    // What is asked next is another.
    await updated(host, { holder: { ...asked, request: { ...request, handoff_id: 'h2', instructions: 'Pay' } } })
    expect(title(host)).toBe('Pay')
  })

  it('comes back if the answer didn’t arrive, and not once it was answered elsewhere', async () => {
    const { host, fake } = await opened([{ ...SHOP, holder: agent() }])
    fake.tabs[0].holder = asked
    await updated(host, { holder: asked })
    fake.hold('browser::handoff::confirm')
    await host.press('handoff-done')
    fake.waiting('browser::handoff::confirm')[0].reject(new Error('the engine is gone'))
    await host.settle()
    expect(title(host)).toBe('Sign in to acme admin')
    await host.emitObserved('browser::on-handoff-resolved', { session_id: 's1', handoff_id: 'h1' })
    expect(exists(host, 'handoff')).toBe(false)
  })

  it('a page being taken says nothing of another', async () => {
    const { host, fake } = await opened([
      { ...SHOP, holder: agent() },
      { ...DOCS, active: true, holder: agent() },
    ])
    fake.hold('browser::sessions::take')
    await host.press('take-over')
    expect(props(host, 'take-over').loading).toBe(true)
    await openTab(host, 's2')
    expect(props(host, 'take-over').loading ?? false).toBe(false)
    await host.press('take-over')
    expect(callsOf(host, 'browser::sessions::take').map((call) => call.session_id)).toEqual(['s1', 's2'])
  })
})

eachApp('what the agent did', () => {
  it('a tap on the line opens the steps, the newest first, and closes them', async () => {
    const { host, fake } = await opened([{ ...SHOP, holder: agent() }])
    fake.steps.s1 = []
    await host.press('line-title')
    expect(exists(host, 'steps')).toBe(false)
    await did(host, step(1, 'Opened the address page'))
    await did(host, step(2, 'Wrote in “Email”'))
    await host.press('line-title')
    expect(steps(host)).toEqual(['Wrote in “Email”', 'Opened the address page'])
    await did(host, step(3, 'Couldn’t press “Pay”', { ok: false }))
    expect(steps(host)[0]).toBe('Couldn’t press “Pay”')
    await host.press('line-sub')
    expect(exists(host, 'steps')).toBe(false)
  })

  it('observes them before it reads them, and only this tab’s', async () => {
    const { host } = await opened([{ ...SHOP, holder: agent() }])
    expect(subsOf(host, 'browser::on-step')).toEqual([tabObserver('s1')])
    // The read goes out once the host has answered that the observer is there.
    const said = (dir: string, of: (entry: unknown[]) => boolean) =>
      host.transcript.findIndex((m) => m.dir === dir && (JSON.parse(m.message) as unknown[][]).some(of))
    const bound = host.requests.find((r) => r.method === 'on' && r.args.fn === 'browser::on-step')?.reqId
    const read = host.requests.find((r) => r.args.fn === 'browser::steps::read')?.reqId
    const answered = said('toVm', (e) => e[0] === 8 && e[1] === bound)
    expect(answered).toBeGreaterThan(0)
    expect(
      said('fromVm', (e) => JSON.stringify(e).includes('browser::steps::read') && e.includes(read)),
    ).toBeGreaterThan(answered)
    await host.env({ visible: false })
    expect(subsOf(host, 'browser::on-step')).toEqual([])
  })

  it('of two with one id the higher change is so, in whichever order they come, after its end too', async () => {
    const { host } = await opened([{ ...SHOP, holder: agent({ step: step(7, 'Wrote in “Postcode”', { rev: 72 }) }) }])
    await did(host, step(7, 'Writing in “Postcode”', { rev: 71, ended: null, ok: null }))
    expect(title(host)).toBe('Wrote in “Postcode”')
    // It went on, and an older step that comes late is no newer one.
    await did(host, step(7, 'Writing in “Postcode”', { rev: 73, ended: null, ok: null }))
    await did(host, step(6, 'Pressed “Next”', { rev: 74 }))
    expect(title(host)).toBe('Writing in “Postcode”')
    await host.press('line-title')
    expect(steps(host)).toEqual(['Writing in “Postcode”', 'Pressed “Next”'])
  })

  it('a step told while the read was out stays; what the worker no longer has goes', async () => {
    const fake = new FakeBrowser([{ ...SHOP, holder: agent() }])
    fake.steps.s1 = [step(9, 'Pressed “Pay”'), step(8, 'Wrote in “Card”')]
    const { host } = await start({ fake, now: NOW })
    await openTab(host, 's1')
    await host.settle()
    await host.press('line-title')
    expect(steps(host)).toHaveLength(2)
    // The worker began again, with new steps from the first on.
    fake.hold('browser::steps::read')
    await host.env({ visible: false })
    await host.env({ visible: true })
    await did(host, step(2, 'Wrote in “Email”'))
    fake.release('browser::steps::read', { steps: [step(1, 'Opened the address page')] })
    await host.settle()
    expect(steps(host)).toEqual(['Wrote in “Email”', 'Opened the address page'])
  })

  it('of two reads the one asked for last is so, whichever answers first', async () => {
    const fake = new FakeBrowser([{ ...SHOP, holder: agent() }])
    const { host } = await start({ fake, now: NOW })
    await openTab(host, 's1')
    await host.press('line-title')
    fake.hold('browser::steps::read')
    for (const visible of [false, true, false, true]) await host.env({ visible })
    const [early, late] = fake.waiting('browser::steps::read')
    const answer = async (read: typeof early, ...did: object[]) => {
      read.resolve({ steps: did })
      await host.settle()
    }
    await answer(late, step(2, 'Pressed “Next”'), step(1, 'Opened the address page'))
    await host.press('line-title')
    expect(steps(host)).toEqual(['Pressed “Next”', 'Opened the address page'])
    await answer(early, step(1, 'Opened the address page'))
    expect(steps(host)).toEqual(['Pressed “Next”', 'Opened the address page'])
  })

  it('an early read is good for as long as no later one answered', async () => {
    const fake = new FakeBrowser([{ ...SHOP, holder: agent() }])
    const { host } = await start({ fake, now: NOW })
    await openTab(host, 's1')
    fake.hold('browser::steps::read')
    for (const visible of [false, true, false, true]) await host.env({ visible })
    const [early, late] = fake.waiting('browser::steps::read')
    late.reject(new Error('the engine is busy'))
    await host.settle()
    early.resolve({ steps: [step(1, 'Opened the address page')] })
    await host.settle()
    await host.press('line-title')
    expect(steps(host)).toEqual(['Opened the address page'])
  })

  it('the list of them closes with the line, and stays closed as an agent comes back', async () => {
    const fake = new FakeBrowser([{ ...SHOP, holder: agent() }])
    fake.steps.s1 = [step(1, 'Opened the address page')]
    const { host } = await start({ fake, now: NOW })
    await openTab(host, 's1')
    await host.settle()
    await host.press('line-title')
    expect(steps(host)).toHaveLength(1)
    await updated(host, { holder: null })
    expect(exists(host, 'line')).toBe(false)
    await updated(host, { holder: agent() })
    expect(exists(host, 'line')).toBe(true)
    expect(steps(host)).toEqual([])
  })

  it('a step of the agent before is not what this one does', async () => {
    const fake = new FakeBrowser([SHOP])
    fake.steps.s1 = [step(3, 'Pressed “Pay”')]
    const { host } = await start({ fake, now: NOW })
    await openTab(host, 's1')
    await host.settle()
    await updated(host, { holder: agent({ since: NOW }) })
    expect(title(host)).toBe('Using this page')
    await did(host, step(90, 'Opened the address page', { began: NOW + 5 }))
    expect(title(host)).toBe('Opened the address page')
  })

  it('odd steps and a worker without them do no harm', async () => {
    const fake = new FakeBrowser([{ ...SHOP, holder: agent({ step: { id: 'x', text: 4 } }) }])
    fake.overrides['browser::steps::read'] = () => {
      throw new Error('Function browser::steps::read not found')
    }
    const { host } = await start({ fake, now: NOW })
    await openTab(host, 's1')
    await host.settle()
    expect(callsOf(host, 'browser::steps::read')).toHaveLength(1)
    await did(host, { id: 1 })
    await did(host, null)
    expect(title(host)).toBe('Using this page')
    expect(host.failed).toBeNull()
    expect(host.toasts).toEqual([])
  })
})

describe('the Dock', () => {
  it('lies over the page, which ends above it', async () => {
    const { host } = await opened()
    expect(props(host, 'screen').foot).toBe(64)
    // The page isn't laid out again as an agent comes: the line is over it.
    await updated(host, { holder: agent() })
    expect(props(host, 'screen').foot).toBe(64)
    expect(exists(host, 'dock')).toBe(true)
    expect(props(host, 'tabs-count')).toMatchObject({ text: '2', a11yLabel: '2 tabs' })
    await host.press('tabs-count')
    expect(props(host, 'tabs-split').showDetail ?? false).toBe(false)
  })

  it('is never wider than the page, which it would push over the tabs beside it', async () => {
    const { host } = await opened([SHOP], { env: { windowClass: 'wide', platform: 'ipados' } })
    const width = () => props(host, 'dock').width
    // Nobody said yet how wide the page is.
    expect(width()).toBe(-1)
    await host.emit('screen', 'frame', [809, 1100, false])
    expect(width()).toBe(456)
    // Upright, and what the page has when this Dock itself makes it wider.
    await host.emit('screen', 'frame', [456, 1100, false])
    expect(width()).toBe(-1)
    await host.emit('screen', 'frame', [449, 1100, false])
    expect(width()).toBe(-1)
    await host.emit('screen', 'frame', [809, 1100, false])
    await host.env({ windowClass: 'compact' })
    expect(width()).toBe(-1)
  })

  it('takes no width from a page that is only looked at, which has its own', async () => {
    const env = { windowClass: 'wide', platform: 'ipados' } as const
    const { host } = await opened([{ ...SHOP, read_only: true }], { env })
    await host.emit('screen', 'frame', [1280, 800, false])
    expect(props(host, 'dock').width).toBe(-1)
  })

  it('goes small as the person reads on, and comes back', async () => {
    const { host } = await opened([{ ...SHOP, holder: agent({ step: step(1, 'Pressed “Next”') }) }])
    await host.press('line-title')
    await host.drag('screen', 'up')
    expect(exists(host, 'dock')).toBe(false)
    expect(props(host, 'dock-small')).toMatchObject({ text: 'shop.acme.example', icon: 'lock' })
    await host.drag('screen', 'down')
    expect(exists(host, 'dock')).toBe(true)
    // The list of steps doesn't jump back over the page.
    expect(exists(host, 'steps')).toBe(false)
    await host.drag('screen', 'up')
    await host.press('dock-small')
    expect(exists(host, 'dock')).toBe(true)
    // Another page begins with all of it.
    await host.drag('screen', 'up')
    await host.emitObserved('browser::on-navigated', { session_id: 's1', url: 'https://shop.acme.example/pay' })
    expect(exists(host, 'dock')).toBe(true)
  })

  it('gives way to what the page itself asks, which the iii app keeps right over the small one', async () => {
    const { host } = await opened([{ ...SHOP, holder: agent({ step: step(1, 'Pressed “Next”') }) }, DOCS])
    await host.press('line-title')
    expect(exists(host, 'steps')).toBe(true)
    await updated(host, { asks: 1 })
    expect(exists(host, 'dock')).toBe(false)
    expect(exists(host, 'dock-small')).toBe(true)
    // The person can open it, to leave the page. Without the list, which would hide the question too.
    await host.press('dock-small')
    expect(exists(host, 'tabs-count')).toBe(true)
    expect(exists(host, 'steps')).toBe(false)
    // Not even as they go back up does it come by itself.
    await host.drag('screen', 'down')
    expect(exists(host, 'dock')).toBe(false)
    await updated(host, { asks: 0 })
    expect(exists(host, 'line')).toBe(true)
  })

  it('is small from the start over a page that waits with a question', async () => {
    const { host } = await opened([{ ...SHOP, asks: 1 }, DOCS])
    expect(exists(host, 'dock')).toBe(false)
    expect(exists(host, 'dock-small')).toBe(true)
    await updated(host, { asks: 0 })
    expect(exists(host, 'dock')).toBe(true)
  })

  it('stays with a request, a fault, and what is being typed; not over a site’s own question', async () => {
    const request = { handoff_id: 'h1', instructions: 'Sign in to acme admin', confirm_label: 'Done' }
    const { host } = await opened([{ ...SHOP, handoffs: [request] }], { ui: choose('Find in page') })
    await host.drag('screen', 'up')
    expect(exists(host, 'handoff')).toBe(true)
    await updated(host, { asks: 1 })
    expect(exists(host, 'dock-small')).toBe(true)
    await updated(host, { asks: 0 })
    await host.emitObserved('browser::on-handoff-resolved', { session_id: 's1', handoff_id: 'h1' })
    await host.drag('screen', 'down')
    await menu(host, 'Find in page')
    await host.drag('screen', 'up')
    expect(exists(host, 'find-bar')).toBe(true)
  })

  it('before catalogue 9 the bar is under the page, with the line over it', async () => {
    const { host } = await opened([{ ...SHOP, holder: agent() }], { catalog: 8 })
    expect(props(host, 'screen').foot).toBeUndefined()
    expect(props(host, 'screen').events).not.toContain('drag')
    expect(exists(host, 'dock')).toBe(false)
    const under = (host.find('tab').slots?.children ?? []).map((n) => n.props?.testTag ?? n.type)
    expect(under.filter((tag) => tag !== 'Divider')).toEqual(['Box', 'line', 'bars'])
  })
})

describe('the states', () => {
  it('a page that wakes shows its last picture until it is there', async () => {
    const { host } = await opened([SHOP, DOCS], {}, 's2')
    expect(title(host)).toBe('Waking this page')
    expect(props(host, 'line-sub').text).toBe('Last used')
    expect(props(host, 'line-at')).toMatchObject({ at: NOW - 3 * 3_600_000, style: 'time' })
    expect(props(host, 'last-picture')).toMatchObject({ session: 's2', mode: 'view' })
    await host.emit('screen', 'ready')
    expect(exists(host, 'last-picture')).toBe(false)
    expect(exists(host, 'line')).toBe(false)
  })

  it('and not for good, if its own picture never comes', async () => {
    const { host } = await opened([SHOP, DOCS], {}, 's2')
    await host.emitObserved('browser::on-session-updated', { session_id: 's2', active: true, url: DOCS.url })
    await host.tick(3000)
    expect(exists(host, 'last-picture')).toBe(false)
  })

  it('a page that didn’t load keeps the address it was asked for, and its picture says so', async () => {
    const { host, fake } = await opened()
    const fault = 'chrome-error://chromewebdata/'
    fake.overrides['browser::navigate'] = () => ({ ok: false, url: fault, error: 'net::ERR_NAME_NOT_RESOLVED' })
    fake.tabs[0].url = fault
    await host.press('address')
    await host.type('address-field', 'shop.acme.exmaple')
    await host.submit('address-field')
    await updated(host, { url: fault, title: 'shop.acme.exmaple' })
    await host.emitObserved('browser::on-navigated', { session_id: 's1', url: fault })
    await host.tick(200)
    expect(title(host)).toBe("Couldn't load shop.acme.exmaple")
    expect(props(host, 'address').text).toBe('shop.acme.exmaple')
    await host.press('tabs-count')
    expect(props(host, 'who:s1').text).toBe("Didn't load")
  })

  it('without a connection the page stays, with how old it is; what needs one is off', async () => {
    const { host } = await opened([{ ...SHOP, holder: agent() }])
    await host.tick(2000)
    await host.env({ online: false })
    expect(exists(host, 'offline')).toBe(true)
    expect(title(host)).toBe('The page as it was')
    expect(props(host, 'line-at').at).toBe(NOW + 2000)
    // Its time: "now" would say that it is as it is.
    expect(props(host, 'line-at').style).toBe('time')
    expect(exists(host, 'take-over')).toBe(false)
    expect(props(host, 'screen').session).toBe('s1')
    expect(props(host, 'back').enabled).toBe(false)
    await host.env({ online: true })
    expect(exists(host, 'agent')).toBe(true)
  })

  it('opened without one it doesn’t say an age it doesn’t know', async () => {
    const fake = new FakeBrowser([SHOP])
    const { host } = await start({ fake, now: NOW })
    await host.env({ online: false })
    await host.press('open:s1')
    expect(title(host)).toBe('The page as it was')
    expect(exists(host, 'line-at')).toBe(false)
  })
})

/** The grid of tabs (screens.md §5, Phone-Tabs, Fold-Page, Desk-Page): who comes first, what a cell says, Undo, a new tab. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import { callsOf, choose, crossTab, exists, FakeBrowser, type FakeTab, ids, openTab, start } from './fake'

const SHOP: FakeTab[] = [
  { session_id: 's1', url: 'https://shop.acme.example/checkout', title: 'Where should it go?' },
  { session_id: 's2', url: 'https://shop.acme.example/lamp', title: 'Desk lamp, brass' },
  { session_id: 's3', url: 'https://paylane.example/docs', title: 'Receive a webhook', active: false },
  { session_id: 's4', url: 'https://admin.acme.example/', title: 'Sign in to acme admin', incognito: true },
]
const CHECKOUT = { id: 'c1', name: 'Checkout redesign' }

const props = (host: TestHost, tag: string) => host.find(tag).props ?? {}
const who = (host: TestHost, id: string) => props(host, `who:${id}`).text
const updated = (host: TestHost, id: string, now: object) =>
  host.emitObserved('browser::on-session-updated', { session_id: id, active: true, timestamp: 1, ...now })

/** What this app was told of a tab last, in a slow read that began before. */
async function slowRead(host: TestHost, fake: FakeBrowser) {
  const before = { sessions: fake.tabs.map((t) => ({ active: true, asks: 0, ...t })) }
  fake.hold('browser::sessions::list')
  await host.emit('tabs', 'refresh')
  return async () => {
    fake.release('browser::sessions::list', before)
    await host.settle()
  }
}

describe('a cell', () => {
  it('is the page as it is, small: it wakes nothing, sends nothing back, and goes to its top', async () => {
    const { host } = await start({ tabs: SHOP })
    const picture = props(host, 'picture:s1')
    expect(picture).toMatchObject({ session: 's1', mode: 'view', region: [0, 0, 1, 0.05] })
    const wire = picture.wire as Record<string, { fn: string; args: Record<string, unknown> }>
    expect(Object.keys(wire).sort()).toEqual(['frames', 'pull', 'start', 'stop'])
    expect(wire.start.args).toMatchObject({ preview: true, max_width: 340, every_ms: 1000 })
    expect(wire.pull.args.preview).toBe(true)
    // A sleeping one has its last picture, by the same call.
    expect(props(host, 'picture:s3').session).toBe('s3')
  })

  it('two stand side by side on a phone', async () => {
    const { host } = await start({ tabs: SHOP.slice(0, 3) })
    const [a, b, c] = host.tiles('cells', 358) as { x: number; y: number; w: number }[]
    expect([a.y, b.y]).toEqual([0, 0])
    expect(b.x).toBeGreaterThan(a.w)
    expect(c.y).toBeGreaterThan(0)
  })

  it('says who has the page, that it sleeps, or its site', async () => {
    const { host } = await start({
      tabs: [
        { ...SHOP[0], holder: { kind: 'agent', conversation: CHECKOUT, since: 1 } },
        SHOP[1],
        SHOP[2],
        { ...SHOP[1], session_id: 's5', holder: { kind: 'agent', since: 1 } },
        { ...SHOP[1], session_id: 's6', holder: { kind: 'person', conversation: CHECKOUT, since: 1 } },
        { ...SHOP[1], session_id: 's7', holder: { kind: 'robot' } },
      ],
    })
    expect(who(host, 's1')).toBe('Checkout redesign')
    expect(who(host, 's2')).toBe('shop.acme.example')
    expect(who(host, 's3')).toBe('Asleep')
    // A conversation without a name, and who this app doesn't know.
    expect(who(host, 's5')).toBe('An agent')
    expect(who(host, 's6')).toBe('You have it')
    expect(who(host, 's7')).toBe('shop.acme.example')
  })

  it('one that changes redraws nothing of the others', async () => {
    const many = Array.from({ length: 30 }, (_, i) => ({
      session_id: `m${i}`,
      url: `https://shop.acme.example/${i}`,
      title: `Lamp ${i}`,
    }))
    const { host } = await start({ tabs: many })
    const from = host.ops.length
    await updated(host, 'm7', {
      url: 'https://shop.acme.example/7',
      title: 'Sold out',
      holder: { kind: 'agent', since: 1 },
    })
    const ops = host.ops.slice(from)
    expect(props(host, 'title:m7').text).toBe('Sold out')
    expect(who(host, 'm7')).toBe('An agent')
    // Its title, who has it, and the dot beside that.
    expect(ops.length).toBeLessThan(8)
  })

  it('more tabs than one Tiles takes are all there, some at a time', async () => {
    const many = Array.from({ length: 130 }, (_, i) => ({ session_id: `m${i}`, url: 'https://shop.acme.example/' }))
    const { host } = await start({ tabs: many })
    // Never as many in one turn as an app would end the script for.
    const made = host.messages.map((m) => m.split('"picture:m').length - 1)
    expect(Math.max(...made)).toBeLessThanOrEqual(20)
    for (let i = 0; i < 8; i++) await host.tick(0)
    expect(ids(host)).toHaveLength(130)
    expect(host.findAll('cells').map((n) => (n.props?.ids as string[]).length)).toEqual([60, 60, 10])
    expect(host.failed).toBeNull()
  })

  it('stands still while a page is over the grid, and before catalogue 9 past the first ones', async () => {
    const { host } = await start({ tabs: SHOP })
    expect(props(host, 'picture:s2').enabled ?? true).toBe(true)
    await host.press('open:s1')
    expect(props(host, 'picture:s2').enabled).toBe(false)
    await host.press('tabs-count')
    expect(props(host, 'picture:s2').enabled).toBe(true)

    const many = Array.from({ length: 15 }, (_, i) => ({ session_id: `m${i}`, url: 'https://shop.acme.example/' }))
    const old = await start({ tabs: many, catalog: 8 })
    expect(exists(old.host, 'picture:m11')).toBe(true)
    expect(exists(old.host, 'picture:m12')).toBe(false)
  })
})

describe('the order', () => {
  it('who waits for the person comes first, with its button; the others keep their place', async () => {
    const { host, fake } = await start({ tabs: SHOP })
    expect(ids(host)).toEqual(['s1', 's2', 's3', 's4'])
    const request = { handoff_id: 'h1', instructions: 'Sign in to acme admin', confirm_label: 'I’m signed in' }
    await updated(host, 's2', { holder: { kind: 'asked', conversation: CHECKOUT, since: 1, request } })
    expect(ids(host)).toEqual(['s2', 's1', 's3', 's4'])
    expect(props(host, 'why:s2').text).toBe('Checkout redesign waits for you')
    expect(props(host, 'waits:s2').tone).toBe('attention')
    // A site's own question too, and it is said as what it is.
    Object.assign(fake.tabs[3], { asks: 1, holder: { kind: 'agent', since: 7 } })
    fake.tabs[1].holder = { kind: 'asked', conversation: CHECKOUT, since: 1, request }
    await host.tick(150)
    expect(ids(host)).toEqual(['s2', 's4', 's1', 's3'])
    expect(props(host, 'why:s4').text).toBe('The page asks you something')
    // Since when, only where the worker says it: a holder's moment is not the question's.
    expect(props(host, 'since:s2').at).toBe(1)
    expect(exists(host, 'since:s4')).toBe(false)
    await host.press('open:s4')
    expect(props(host, 'screen').session).toBe('s4')
  })

  it('a question answered elsewhere puts the tab back in its place', async () => {
    const { host } = await start({ tabs: [SHOP[0], { ...SHOP[1], asks: 1 }] })
    expect(ids(host)).toEqual(['s2', 's1'])
    const reads = () => callsOf(host, 'browser::sessions::list').length
    const read = reads()
    // The event says it, before any read; and nothing is read for as long as it waits.
    await host.tick(20_000)
    expect(reads()).toBe(read)
    await updated(host, 's2', { asks: 0 })
    expect(ids(host)).toEqual(['s1', 's2'])
  })

  it('an event without the questions leaves them as they were read', async () => {
    const { host } = await start({ tabs: [SHOP[0], { ...SHOP[1], asks: 1 }] })
    await updated(host, 's2', { title: 'Desk lamp, brass' })
    expect(ids(host)).toEqual(['s2', 's1'])
  })
})

describe('an event that comes before the read', () => {
  it('wins over a read that began before it, and not over one that began after', async () => {
    const { host, fake } = await start({ tabs: SHOP })
    const answer = await slowRead(host, fake)
    await updated(host, 's1', {
      url: 'https://shop.acme.example/thanks',
      title: 'Thank you',
      holder: { kind: 'agent', conversation: CHECKOUT, since: 1 },
      asks: 1,
    })
    await answer()
    expect(ids(host)[0]).toBe('s1')
    await updated(host, 's1', { asks: 0 })
    expect(props(host, 'title:s1').text).toBe('Thank you')
    expect(who(host, 's1')).toBe('Checkout redesign')
    // The next read knows more.
    Object.assign(fake.tabs[0], { title: 'Your order', holder: null })
    await host.tick(150)
    expect(props(host, 'title:s1').text).toBe('Your order')
    expect(who(host, 's1')).toBe('shop.acme.example')
  })
})

describe('an event during a read', () => {
  it('is newer than the read in what it says, and in nothing else', async () => {
    const holder = { kind: 'agent', conversation: CHECKOUT, since: 1 }
    const { host, fake } = await start({ tabs: [SHOP[1], { ...SHOP[0], holder, asks: 1 }] })
    await updated(host, 's1', { title: 'Where should it go?' })
    expect(ids(host)).toEqual(['s1', 's2'])
    Object.assign(fake.tabs[1], { holder: null, title: 'Thank you' })
    const answer = await slowRead(host, fake)
    // Two of them, and each has its own.
    await updated(host, 's1', { asks: 0 })
    const url = 'https://paylane.example/paid'
    await host.emitObserved('browser::on-navigated', { session_id: 's1', url, timestamp: 1 })
    await answer()
    expect(ids(host)).toEqual(['s2', 's1'])
    expect(props(host, 'title:s1').text).toBe('Thank you')
    expect(who(host, 's1')).toBe('paylane.example')
  })
})

describe('Undo', () => {
  /** A host whose toasts wait for `answer`. */
  async function closing(tabs = SHOP) {
    let answer = (_: boolean) => {}
    const fake = new FakeBrowser(tabs)
    const started = await start({ fake, ui: { toast: () => new Promise<boolean>((done) => (answer = done)) } })
    const tap = async (undo: boolean) => {
      answer(undo)
      await started.host.settle()
    }
    return { ...started, tap }
  }

  it('a closed tab goes at once, and is stopped once the notice is gone', async () => {
    const { host, tap } = await closing()
    await host.press('close:s2')
    expect(ids(host)).toEqual(['s1', 's3', 's4'])
    expect(host.toasts.at(-1)).toMatchObject({ text: 'Closed Desk lamp, brass', action: 'Undo' })
    // A read meanwhile doesn't bring it back.
    await host.emit('tabs', 'refresh')
    expect(ids(host)).toEqual(['s1', 's3', 's4'])
    expect(callsOf(host, 'browser::sessions::stop')).toEqual([])
    await tap(false)
    expect(callsOf(host, 'browser::sessions::stop')).toEqual([{ session_id: 's2' }])
  })

  it('Undo brings it back to its place, and nothing was stopped', async () => {
    const { host, tap } = await closing()
    await host.press('close:s2')
    await tap(true)
    expect(ids(host)).toEqual(['s1', 's2', 's3', 's4'])
    await host.tick(20_000)
    expect(ids(host)).toEqual(['s1', 's2', 's3', 's4'])
    expect(callsOf(host, 'browser::sessions::stop')).toEqual([])
  })

  it('brings each of two back beside the neighbours it had, in whichever order', async () => {
    const four = ['a', 'b', 'c', 'd'].map((id) => ({ session_id: id, url: `https://shop.acme.example/${id}` }))
    const all = four.map((t) => t.session_id)
    for (const first of all)
      for (const second of all)
        for (const back of [
          [0, 1],
          [1, 0],
        ]) {
          if (first === second) continue
          const undo: ((_: boolean) => void)[] = []
          const fake = new FakeBrowser(four)
          const ui = { toast: () => new Promise<boolean>((done) => undo.push(done)) }
          const { host } = await start({ fake, ui })
          await host.press(`close:${first}`)
          await host.press(`close:${second}`)
          // No read puts them right.
          fake.hold('browser::sessions::list')
          for (const which of back) {
            undo[which](true)
            await host.settle()
          }
          expect([first, second, back, ids(host)]).toEqual([first, second, back, all])
        }
  })

  it('it comes back as it is by then, by what was heard of it and by what was read', async () => {
    for (const how of ['heard', 'read', 'heard while a read was out']) {
      const { host, fake, tap } = await closing()
      await host.press('close:s2')
      if (how === 'heard') await updated(host, 's2', { asks: 1 })
      else if (how === 'read') {
        fake.tabs[1].asks = 1
        await host.emit('tabs', 'refresh')
      } else {
        const answer = await slowRead(host, fake)
        await updated(host, 's2', { asks: 1 })
        await answer()
      }
      // By what this app has already: the read that follows doesn't answer.
      fake.hold('browser::sessions::list')
      await tap(true)
      expect([how, ...ids(host)]).toEqual([how, 's2', 's1', 's3', 's4'])
      expect(props(host, 'why:s2').text).toBe('The page asks you something')
    }
  })

  it('Undo opens again the page that was open', async () => {
    const { host, tap } = await closing()
    await host.press('open:s1')
    await host.press('close:s1')
    expect(props(host, 'screen').session).toBe('s2')
    await tap(true)
    expect(props(host, 'screen').session).toBe('s1')
  })

  it('stops it all the same when nothing says that the notice is gone, or nobody looks any more', async () => {
    const { host } = await closing()
    await host.press('close:s2')
    await host.tick(15_000)
    expect(callsOf(host, 'browser::sessions::stop')).toEqual([{ session_id: 's2' }])
    await host.press('close:s1')
    await host.env({ visible: false })
    expect(callsOf(host, 'browser::sessions::stop')).toEqual([{ session_id: 's2' }, { session_id: 's1' }])
  })

  it('one that stopped meanwhile is not stopped again, and Undo says so', async () => {
    const { host, fake, tap } = await closing()
    await host.press('close:s2')
    fake.tabs.splice(1, 1)
    await host.emitObserved('browser::on-session-stopped', { session_id: 's2', reason: 'crashed', timestamp: 1 })
    await tap(true)
    expect(host.toasts.at(-1)?.text).toBe('That tab was closed meanwhile')
    expect(ids(host)).toEqual(['s1', 's3', 's4'])
    expect(callsOf(host, 'browser::sessions::stop')).toEqual([])
  })
})

describe('a new tab', () => {
  const VISITS: Record<string, { url: string; title: string; timestamp: number }[]> = {
    s1: [
      { url: 'https://shop.acme.example/checkout', title: 'Checkout', timestamp: 9 },
      { url: 'https://shop.acme.example/lamp', title: 'Desk lamp, brass', timestamp: 5 },
    ],
    s2: [
      { url: 'https://admin.acme.example/orders', title: 'Orders today', timestamp: 7 },
      { url: 'https://shop.acme.example/lamp', title: 'Desk lamp, brass', timestamp: 3 },
      { url: 'javascript:alert(1)', title: 'No page', timestamp: 8 },
    ],
    s4: [{ url: 'https://secret.example/', title: 'Kept to itself', timestamp: 99 }],
  }
  const places = (host: TestHost) => host.findAll('place').map((n) => n.props?.title)

  async function drafting(tabs = SHOP) {
    const fake = new FakeBrowser(tabs)
    fake.overrides['browser::history::list'] = (p) => ({ visits: VISITS[p.session_id] ?? [] })
    const started = await start({ fake })
    await started.host.press('search')
    return started
  }

  it('says where the open tabs were, each place once, and nothing of an incognito one', async () => {
    const { host } = await drafting()
    expect(places(host)).toEqual(['Checkout', 'Orders today', 'Desk lamp, brass'])
    expect(callsOf(host, 'browser::history::list').map((p) => p.session_id)).not.toContain('s4')
    await host.type('new-tab-field', 'lamp acme')
    expect(places(host)).toEqual(['Desk lamp, brass'])
    await host.press('place')
    await host.tick(1500)
    expect(callsOf(host, 'browser::navigate')).toEqual([{ session_id: 'n1', url: 'https://shop.acme.example/lamp' }])
  })

  it('has no heading over nothing', async () => {
    const { host } = await drafting([])
    expect(exists(host, 'places-label')).toBe(false)
  })

  it('the last row says what Go does: an address, or a search', async () => {
    const { host } = await drafting()
    expect(exists(host, 'go')).toBe(false)
    await host.type('new-tab-field', 'shop.acme.example')
    expect(props(host, 'go').title).toBe('Go to this address')
    await host.type('new-tab-field', 'desk lamp')
    expect(props(host, 'go').title).toBe('Search the web')
    expect(callsOf(host, 'browser::sessions::start')).toEqual([])
    // Refused, it says so once the person goes.
    await host.type('new-tab-field', 'file:///home/ana')
    expect(exists(host, 'go')).toBe(false)
    await host.submit('new-tab-field')
    expect(host.toasts.at(-1)?.text).toBe('Only web addresses open here')
    expect(callsOf(host, 'browser::sessions::start')).toEqual([])
  })

  it('incognito is a button beside the field', async () => {
    const { host } = await drafting()
    await host.press('incognito')
    expect(props(host, 'new-tab-field').placeholder).toBe('Incognito: nothing is kept')
    await host.type('new-tab-field', 'desk lamp')
    await host.press('go')
    expect(callsOf(host, 'browser::sessions::start')).toEqual([{ incognito: true, preview: false }])
  })

  it('who left before it opened stays where they went', async () => {
    const { host, fake } = await drafting()
    fake.hold('browser::sessions::start')
    await host.type('new-tab-field', 'desk lamp')
    await host.submit('new-tab-field')
    await host.emit('tabs-split', 'dismiss')
    fake.release('browser::sessions::start')
    await host.tick(0)
    expect(exists(host, 'screen')).toBe(false)
    expect(ids(host)).toContain('n1')
    expect(callsOf(host, 'browser::navigate')).toHaveLength(1)
  })

  it('one that is slow to open doesn’t take the place of the next one, where something is typed', async () => {
    const { host, fake } = await drafting()
    fake.hold('browser::sessions::start')
    await host.type('new-tab-field', 'desk lamp')
    await host.submit('new-tab-field')
    await host.emit('tabs-split', 'dismiss')
    await host.press('search')
    await host.type('new-tab-field', 'oak shelf')
    fake.release('browser::sessions::start')
    await host.tick(0)
    expect(props(host, 'new-tab-field').value).toBe('oak shelf')
    // It is there, and went where it was sent.
    expect(callsOf(host, 'browser::navigate')).toHaveLength(1)
    await host.emit('tabs-split', 'dismiss')
    expect(ids(host)).toContain('n1')
  })

  it('incognito, chosen while it opens, is still the same new tab', async () => {
    const { host, fake } = await drafting()
    fake.hold('browser::sessions::start')
    await host.type('new-tab-field', 'desk lamp')
    await host.submit('new-tab-field')
    await host.press('incognito')
    fake.release('browser::sessions::start')
    await host.settle()
    expect(props(host, 'screen').session).toBe('n1')
  })
})

describe('a new tab over the page of another', () => {
  const OPENED: FakeTab[] = [SHOP[0], { ...SHOP[1], opener: 's1' }, { ...SHOP[1], session_id: 's5' }]
  /** The person types in it, with tab `id` behind. */
  async function typing(id: string, options: Parameters<typeof start>[0] = {}) {
    const env = { windowClass: 'wide', platform: 'macos' } as never
    const { host, fake } = await start({ tabs: OPENED, env, ...options })
    await host.press(`open:${id}`)
    await host.press('new-tab')
    await host.type('new-tab-field', 'oak shelf')
    return { host, fake, typed: () => props(host, 'new-tab-field').value }
  }

  it('keeps what is typed as that page’s tab ends, is missing, or opens a window', async () => {
    for (const end of ['stopped', 'missing', 'window']) {
      const { host, fake, typed } = await typing(end === 'window' ? 's1' : 's2')
      if (end === 'window') {
        const window = { session_id: 'w1', url: 'https://shop.acme.example/size', opener: 's1', by: 'agent' }
        await host.emitObserved('browser::on-session-started', { ...window, timestamp: 1 })
      } else {
        fake.tabs.splice(1, 1)
        if (end === 'stopped')
          await host.emitObserved('browser::on-session-stopped', { session_id: 's2', reason: 'closed', timestamp: 1 })
        else await host.emit('tabs', 'refresh')
      }
      await host.tick(150)
      expect([end, typed()]).toEqual([end, 'oak shelf'])
      // Put aside, the page behind it is the one it led back to.
      await host.press('new-tab-cancel')
      expect([end, props(host, 'screen').session]).toEqual([end, 's1'])
    }
  })

  it('keeps it as the person closes that page among the tabs, and as Undo brings it back', async () => {
    let answer = (_: boolean) => {}
    const ui = { toast: () => new Promise<boolean>((done) => (answer = done)) }
    const { host, typed } = await typing('s2', { ui })
    await host.press('close:s2')
    expect(typed()).toBe('oak shelf')
    answer(true)
    await host.settle()
    expect(typed()).toBe('oak shelf')
    await host.press('new-tab-cancel')
    expect(props(host, 'screen').session).toBe('s2')
  })

  it('keeps it as a closed page that is opened again takes its place behind', async () => {
    const env = { windowClass: 'wide', platform: 'macos' } as never
    const { host, fake } = await start({ tabs: OPENED, env })
    await host.press('open:s5')
    fake.tabs.splice(2, 1)
    await host.emitObserved('browser::on-session-stopped', { session_id: 's5', reason: 'crashed', timestamp: 1 })
    fake.hold('browser::sessions::start')
    await host.press('open-again')
    await host.press('new-tab')
    await host.type('new-tab-field', 'oak shelf')
    fake.release('browser::sessions::start')
    await host.settle()
    expect(props(host, 'new-tab-field').value).toBe('oak shelf')
    await host.press('new-tab-cancel')
    expect(props(host, 'screen').session).toBe('n1')
  })

  it('goes as the person picks a tab', async () => {
    const { host } = await typing('s2')
    await host.press('open:s5')
    expect(exists(host, 'new-tab-field')).toBe(false)
    expect(props(host, 'screen').session).toBe('s5')
  })
})

describe('a wide window', () => {
  const wide = (platform: string, options: Parameters<typeof start>[0] = {}) =>
    start({ tabs: SHOP, ...options, env: { windowClass: 'wide', platform } as never })
  /** What stands side by side, from the left. */
  const side = (host: TestHost) =>
    (host.find('beside').slots?.children ?? []).map((n) => (n.props?.testTag === 'tabs-panel' ? 'tabs' : n.type))

  it('has nothing beside the tabs once the open one is closed and the others sleep', async () => {
    const { host } = await wide('android', { tabs: [SHOP[0], { ...SHOP[1], active: false }] })
    await openTab(host, 's1')
    await crossTab(host, 's1')
    expect(exists(host, 'no-tab-open')).toBe(true)
    expect(ids(host)).toEqual(['s2'])
  })

  it('has the tabs beside the page: at its right in the hands, at its left on a computer', async () => {
    const hands = await wide('android')
    expect(side(hands.host)).toEqual(['Column', 'Divider', 'tabs'])
    expect(exists(hands.host, 'no-tab-open')).toBe(true)
    await hands.host.press('open:s1')
    expect(props(hands.host, 'screen').session).toBe('s1')
    expect(exists(hands.host, 'open:s2')).toBe(true)
    // The page behind it is no page over it.
    expect(props(hands.host, 'tabs-split').showDetail ?? false).toBe(false)

    const desk = await wide('macos')
    expect(side(desk.host)).toEqual(['tabs', 'Divider', 'Column'])
  })

  it('the tabs can be put away, and stay so the next time', async () => {
    const { host } = await wide('android')
    // With no page there is nothing to make room for.
    expect(exists(host, 'hide-tabs')).toBe(false)
    await host.press('open:s1')
    await host.press('hide-tabs')
    expect(exists(host, 'tabs-panel')).toBe(false)
    expect([...host.storage.values()]).toContain(false)

    const again = await wide('android', { storage: Object.fromEntries(host.storage) })
    await again.host.press('open:s1')
    expect(exists(again.host, 'tabs-panel')).toBe(false)
    await again.host.press('tabs-count')
    expect(exists(again.host, 'tabs-panel')).toBe(true)
  })

  it('a computer has the bar over the page, with every button, and one that brings the tabs back', async () => {
    const { host } = await wide('macos')
    await host.press('open:s1')
    expect(props(host, 'address').text).toBe('shop.acme.example/checkout')
    for (const tag of ['back', 'forward', 'reload', 'keyboard', 'tab-menu']) expect(exists(host, tag)).toBe(true)
    expect(exists(host, 'dock')).toBe(false)
    expect(exists(host, 'tabs-count')).toBe(false)
    await host.press('hide-tabs')
    // On the side the tabs open from.
    const bar = (host.find('address-bar').slots?.children ?? []).map((n) => n.props?.testTag)
    expect(bar.slice(0, 2)).toEqual(['tabs-count', 'back'])
    await host.press('tabs-count')
    expect(exists(host, 'tabs-panel')).toBe(true)
  })

  it('a computer has the field of a new tab where a page’s bar is, over what it finds', async () => {
    const order = (host: TestHost) =>
      (host.find('new-tab-screen').slots?.children ?? []).map((n) => n.props?.testTag ?? n.type)
    for (const [platform, wanted] of [
      ['macos', ['new-tab-bar', 'go', 'Spacer']],
      ['android', ['Spacer', 'go', 'new-tab-bar']],
    ] as const) {
      const { host } = await wide(platform)
      await host.press('new-tab')
      await host.type('new-tab-field', 'desk lamp')
      expect(order(host)).toEqual(wanted)
    }
  })

  it('a new tab takes the page’s place, and Cancel gives it back', async () => {
    const { host } = await wide('android')
    await host.press('open:s1')
    await host.press('new-tab')
    expect(exists(host, 'screen')).toBe(false)
    await host.press('new-tab-cancel')
    expect(props(host, 'screen').session).toBe('s1')
  })

  it('opened and closed again, the same page goes on', async () => {
    const { host } = await start({ tabs: SHOP })
    await host.press('open:s1')
    const screen = host.find('screen').id
    await host.env({ windowClass: 'wide' })
    expect(host.find('screen').id).toBe(screen)
    expect(exists(host, 'tabs-panel')).toBe(true)
    await host.env({ windowClass: 'compact' })
    expect(host.find('screen').id).toBe(screen)
    expect(props(host, 'tabs-split').showDetail).toBe(true)
  })
})

describe('the menu of a new tab', () => {
  it('⋮ offers both kinds', async () => {
    const { host } = await start({ tabs: SHOP, ui: choose('New incognito tab') })
    await host.press('browser-menu')
    expect(props(host, 'incognito').active).toBe(true)
  })
})

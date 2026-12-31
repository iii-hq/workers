/** The tabs (design §8.2, §8.4): opening and closing, live re-reads, visibility; and the list of an older iii app. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { describe, expect, it } from 'vitest'
import {
  callsOf,
  crossTab,
  EVERY_CALL,
  eachApp,
  exists,
  FakeBrowser,
  holdTab,
  ids,
  openTab,
  rows,
  start,
  subsOf,
  TABS,
} from './fake'

const LIFECYCLE = [
  'browser::on-session-started',
  'browser::on-session-stopped',
  'browser::on-session-updated',
  'browser::on-navigated',
]

/** Opens a new tab at the shop. */
async function goNew(host: TestHost) {
  await host.type('new-tab-field', 'shop.acme.example')
  await host.submit('new-tab-field')
}

describe('the list of an iii app from before the grid', () => {
  it('groups regular and incognito tabs under headers, with sleeping tabs marked', async () => {
    const { host } = await start({ tabs: TABS, catalog: 1 })
    expect(host.tree()?.props).toMatchObject({ title: 'Browser' })
    expect(rows(host)).toEqual([
      { key: 'header:tabs', kind: 1, title: 'Tabs' },
      { key: 't1', kind: 0, title: 'Example Domain', icon: 'globe', selected: false, subtitle: 'example.com/' },
      { key: 't2', kind: 2, title: 'iii — More application.', icon: 'moon', selected: false, subtitle: 'iii.dev/' },
      { key: 'header:incognito', kind: 1, title: 'Incognito' },
      {
        key: 't3',
        kind: 0,
        title: 'Sign in to GitHub',
        icon: 'eye-off',
        selected: false,
        subtitle: 'github.com/login',
      },
    ])
    // Template 2 (asleep): faint title, the Asleep badge and the close button.
    const list = host.findAll({ type: 'List' }, { templates: true })[0]
    const asleep = host.findAll({ type: 'ListRow', tone: 'faint' }, { templates: true })
    expect(asleep).toHaveLength(1)
    expect(host.findAll({ type: 'Badge', text: 'Asleep' }, { templates: true })).toHaveLength(1)
    expect(list.props).toMatchObject({ kindField: 'kind', testTag: 'tabs' })
  })

  it('names a tab by its title, else its host, else New tab, and hides the blank address', async () => {
    const { host } = await start({
      catalog: 1,
      tabs: [
        { session_id: 'a', url: 'https://news.example.org/today', title: '' },
        { session_id: 'b', url: 'about:blank', title: 'about:blank' },
        { session_id: 'c', url: 'http://localhost:3000/', title: 'Dev' },
      ],
    })
    expect(rows(host).slice(1)).toEqual([
      {
        key: 'a',
        kind: 0,
        title: 'news.example.org',
        icon: 'globe',
        selected: false,
        subtitle: 'news.example.org/today',
      },
      { key: 'b', kind: 0, title: 'New tab', icon: 'globe', selected: false },
      { key: 'c', kind: 0, title: 'Dev', icon: 'globe', selected: false, subtitle: 'localhost:3000/' },
    ])
  })

  it('has who waits for the person over it', async () => {
    const { host } = await start({ catalog: 1, tabs: [TABS[0], { ...TABS[1], active: true, asks: 1 }] })
    expect(host.find('why:t2').props?.text).toBe('The page asks you something')
    await host.press('open:t2')
    expect(host.find('screen').props?.session).toBe('t2')
  })
})

eachApp('the tabs', () => {
  it('opens no tab by itself: the empty state offers New tab and New incognito tab', async () => {
    const { host, fake } = await start({ tabs: [] })
    expect(ids(host)).toEqual([])
    expect(host.find('no-tabs').props).toMatchObject({
      title: 'No tabs',
      description: "Open a page in the engine's browser.",
    })
    expect(callsOf(host, 'browser::sessions::start')).toEqual([])

    await host.press('empty-new-incognito')
    expect(callsOf(host, 'browser::sessions::start')).toEqual([])
    expect(host.find('incognito').props?.active).toBe(true)
    await goNew(host)
    expect(callsOf(host, 'browser::sessions::start')).toEqual([{ incognito: true, preview: false }])
    expect(fake.tabs).toHaveLength(1)
    expect(fake.tabs[0].incognito).toBe(true)
    await host.tick(0)
    expect(ids(host)).toEqual(['n1'])
  })

  it('a new tab opens nothing in the worker before the person says where to', async () => {
    const { host } = await start({ tabs: TABS.slice(0, 1) })
    await host.press('new-tab')
    expect(host.find('tabs-split').props?.showDetail).toBe(true)
    expect(host.find('new-tab-field').props).toMatchObject({ imeAction: 'go', autofocus: true, autocorrect: false })
    expect(callsOf(host, 'browser::sessions::start')).toEqual([])
    await host.press('new-tab-cancel')
    expect(host.find('tabs-split').props?.showDetail ?? false).toBe(false)

    await host.press('new-tab')
    await goNew(host)
    expect(callsOf(host, 'browser::sessions::start')).toEqual([{ preview: false }])
    expect(host.find('screen').props?.session).toBe('n1')
    // The tab is there before the worker's list catches up, and stays after it.
    expect(ids(host)).toEqual(['t1', 'n1'])
    await host.tick(0)
    expect(ids(host)).toEqual(['t1', 'n1'])
  })

  it('the + long press and the ⋮ offer a new incognito tab; the tab limit fails in words', async () => {
    const fake = new FakeBrowser(TABS)
    fake.overrides['browser::sessions::start'] = () => {
      throw Object.assign(new Error('every live tab is watched; close one first (max_sessions 4)'), {
        code: 'invocation_failed',
      })
    }
    const { host } = await start({ fake, ui: { actionMenu: () => 1 } })
    await host.longPress('new-tab')
    await goNew(host)
    expect(host.menus.at(-1)).toMatchObject({
      actions: [
        { label: 'New tab', icon: 'plus' },
        { label: 'New incognito tab', icon: 'eye-off' },
      ],
    })
    expect(callsOf(host, 'browser::sessions::start')).toEqual([{ incognito: true, preview: false }])
    expect(host.toasts.at(-1)).toEqual({
      text: 'every live tab is watched; close one first (max_sessions 4)',
      kind: 'error',
    })
    await host.press('browser-menu')
    expect(host.menus).toHaveLength(2)
  })

  it('tapping a tab opens it; Back (dismiss) closes the detail', async () => {
    const { host } = await start({ tabs: TABS })
    expect(host.find('tabs-split').props?.showDetail ?? false).toBe(false)
    expect(exists(host, 'screen')).toBe(false)
    await openTab(host, 't1')
    expect(host.find('tabs-split').props?.showDetail).toBe(true)
    await host.emit('tabs-split', 'dismiss')
    expect(host.find('tabs-split').props?.showDetail ?? false).toBe(false)
    expect(exists(host, 'screen')).toBe(false)
  })

  it('closing the open tab goes to the next that is awake, else to the one before, else to none', async () => {
    const { host, fake } = await start({ tabs: TABS })
    await openTab(host, 't1')
    await crossTab(host, 't1')
    expect(callsOf(host, 'browser::sessions::stop')).toEqual([{ session_id: 't1' }])
    // Not t2, which sleeps.
    expect(host.find('screen').props?.session).toBe('t3')
    await host.tick(0)
    expect(fake.tabs.map((t) => t.session_id)).toEqual(['t2', 't3'])

    // Only the sleeping one is left: nobody picked it, so it sleeps on.
    await crossTab(host, 't3')
    await host.tick(0)
    expect(exists(host, 'screen')).toBe(false)
    expect(host.find('tabs-split').props?.showDetail ?? false).toBe(false)
    expect(ids(host)).toEqual(['t2'])
    expect(fake.tabs[0].active).toBe(false)

    // None at all: the empty state.
    await crossTab(host, 't2')
    await host.tick(0)
    expect(exists(host, 'no-tabs')).toBe(true)
  })

  it('and to the left where nothing on the right is awake, the nearest first', async () => {
    const tab = (n: number, active = true) => ({
      session_id: `t${n}`,
      url: `https://acme.example/${n}`,
      title: '',
      active,
    })
    const { host } = await start({ tabs: [tab(1), tab(2), tab(3, false), tab(4), tab(5, false)] })
    await openTab(host, 't4')
    await crossTab(host, 't4')
    expect(host.find('screen').props?.session).toBe('t2')
  })

  it('closing a tab that is not open leaves the open one', async () => {
    const { host } = await start({ tabs: TABS })
    await openTab(host, 't3')
    await crossTab(host, 't1')
    await host.tick(0)
    expect(host.find('screen').props?.session).toBe('t3')
    expect(ids(host)).toEqual(['t2', 't3'])
  })

  it('holding a tab down offers Open, Copy URL, Share URL and Close tab', async () => {
    let answer = 1
    const { host, fake } = await start({ tabs: TABS, ui: { actionMenu: () => answer } })
    await holdTab(host, 't1')
    expect(host.menus.at(-1)).toMatchObject({
      title: 'Example Domain',
      subtitle: 'example.com/',
      actions: [{ label: 'Open' }, { label: 'Copy URL' }, { label: 'Share URL' }, { label: 'Close tab' }],
    })
    expect(host.clipboard).toEqual(['https://example.com/'])
    answer = 2
    await holdTab(host, 't1')
    expect(host.shared.at(-1)).toEqual({ text: 'https://example.com/', title: 'Example Domain' })
    answer = 0
    await holdTab(host, 't3')
    expect(host.find('screen').props?.session).toBe('t3')
    answer = 3
    await holdTab(host, 't1')
    expect(fake.tabs.map((t) => t.session_id)).toEqual(['t2', 't3'])
  })
})

eachApp('live', () => {
  it('observes the four lifecycle functions unfiltered, then reads; each event re-reads 150 ms later', async () => {
    const { host, fake } = await start({ tabs: TABS })
    for (const t of LIFECYCLE) expect(subsOf(host, t)).toEqual([EVERY_CALL])
    expect(callsOf(host, 'browser::sessions::list')).toHaveLength(1)
    // The read comes after the observers (observe first, read after ready).
    const firstList = host.requests.findIndex((r) => r.args.fn === 'browser::sessions::list')
    const lastOn = host.requests.map((r) => r.method).lastIndexOf('on')
    expect(firstList).toBeGreaterThan(lastOn)

    fake.tabs[1].active = true
    fake.tabs[1].title = 'iii'
    await host.emitObserved('browser::on-session-updated', {
      session_id: 't2',
      active: true,
      url: 'https://iii.dev/',
      title: 'iii',
    })
    await host.emitObserved('browser::on-navigated', { session_id: 't1', url: 'https://example.com/a' })
    await host.tick(100)
    expect(callsOf(host, 'browser::sessions::list')).toHaveLength(1)
    await host.tick(50)
    expect(callsOf(host, 'browser::sessions::list')).toHaveLength(2)
    const said = (where: TestHost) =>
      where.findAll('title:t2')[0]?.props?.text ?? rows(where).find((r) => r.key === 't2')?.title
    expect(said(host)).toBe('iii')
  })

  it('goes with the window a tap opened, and back when it ends, one step at a time', async () => {
    const { host, fake } = await start({ tabs: TABS })
    const opens = async (opener: string, id: string, by: string) => {
      const window = { session_id: id, url: `https://pay.example/${id}`, opener, active: true }
      fake.tabs.splice(fake.tabs.findIndex((t) => t.session_id === opener) + 1, 0, { title: '', ...window })
      await host.emitObserved('browser::on-session-started', { ...window, by, preview: false })
    }
    const ends = async (id: string, reason: string) => {
      fake.tabs = fake.tabs.filter((t) => t.session_id !== id)
      await host.emitObserved('browser::on-session-stopped', { session_id: id, reason })
    }
    const shown = () => host.find('screen').props?.session

    await openTab(host, 't1')
    await opens('t1', 'w1', 'person')
    expect(shown()).toBe('w1')
    // Below the tab it came from, before the worker's list says so.
    expect(ids(host)).toEqual(['t1', 'w1', 't2', 't3'])
    await opens('w1', 'w2', 'agent')
    expect(shown()).toBe('w2')
    // One that the page opens on its own, or that comes from another tab, is only in the list.
    await opens('w2', 'w3', 'page')
    await opens('t2', 'w4', 'person')
    expect(shown()).toBe('w2')
    await host.tick(150)
    expect(shown()).toBe('w2')

    await ends('w2', 'closed')
    expect(shown()).toBe('w1')
    await crossTab(host, 'w1')
    expect(shown()).toBe('t1')

    // Whoever went elsewhere stays there.
    await opens('t1', 'w5', 'person')
    await openTab(host, 't3')
    await ends('w5', 'closed')
    expect(shown()).toBe('t3')
    // No page was loaded again for the way.
    expect(callsOf(host, 'browser::history')).toEqual([])
  })

  it('goes back to the tab that opened a window whose end it missed', async () => {
    const { host, fake } = await start({ tabs: TABS })
    await openTab(host, 't1')
    fake.tabs.splice(1, 0, { session_id: 'w1', url: 'https://pay.example/', title: '', opener: 't1', active: true })
    await host.emitObserved('browser::on-session-started', {
      session_id: 'w1',
      url: 'https://pay.example/',
      opener: 't1',
      by: 'person',
    })
    await host.tick(150)
    expect(host.find('screen').props?.session).toBe('w1')
    fake.tabs.splice(1, 1)
    await host.emitObserved('browser::on-navigated', { session_id: 't2', url: 'https://iii.dev/' })
    await host.tick(150)
    expect(host.find('screen').props?.session).toBe('t1')
  })

  it('keeps no row of a window whose end was heard before its start', async () => {
    const { host } = await start({ tabs: TABS })
    await openTab(host, 't1')
    const window = { session_id: 'w1', url: 'https://pay.example/', opener: 't1' }
    await host.emitObserved('browser::on-session-stopped', { session_id: 'w1', reason: 'closed' })
    await host.emitObserved('browser::on-session-started', { ...window, by: 'person' })
    await host.tick(150)
    expect(host.find('screen').props?.session).toBe('t1')
    expect(ids(host)).toEqual(['t1', 't2', 't3'])
  })

  it('keeps a window that a read on its way does not know yet', async () => {
    const { host, fake } = await start({ tabs: TABS })
    await openTab(host, 't1')
    let answer = (_: unknown) => {}
    fake.overrides['browser::sessions::list'] = () => new Promise((done) => (answer = done))
    await host.emitObserved('browser::on-navigated', { session_id: 't2', url: 'https://iii.dev/' })
    await host.tick(150)
    const window = { session_id: 'w1', url: 'https://pay.example/', opener: 't1' }
    await host.emitObserved('browser::on-session-started', { ...window, by: 'person' })
    delete fake.overrides['browser::sessions::list']
    const before = [...fake.tabs]
    fake.tabs.splice(1, 0, { title: '', active: true, ...window })
    answer({ sessions: before })
    await host.tick(0)
    expect(host.find('screen').props?.session).toBe('w1')
    await host.tick(150)
    expect(host.find('screen').props?.session).toBe('w1')
    expect(ids(host)).toEqual(['t1', 'w1', 't2', 't3'])
  })
  it('keeps every window that opened since a read began', async () => {
    const { host, fake } = await start({ tabs: TABS })
    await openTab(host, 't1')
    let answer = (_: unknown) => {}
    fake.overrides['browser::sessions::list'] = () => new Promise((done) => (answer = done))
    await host.emitObserved('browser::on-navigated', { session_id: 't2', url: 'https://iii.dev/' })
    await host.tick(150)
    const first = { session_id: 'w1', url: 'https://pay.example/', opener: 't1' }
    const second = { session_id: 'w2', url: 'https://bank.example/', opener: 'w1' }
    await host.emitObserved('browser::on-session-started', { ...first, by: 'person' })
    await host.emitObserved('browser::on-session-started', { ...second, by: 'person' })
    // The next read is slow too.
    answer({ sessions: [...fake.tabs] })
    await host.tick(0)
    const keys = ids(host)
    expect(keys).toContain('w1')
    expect(keys).toContain('w2')
    // The end of the second leads back to the first.
    await host.emitObserved('browser::on-session-stopped', { session_id: 'w2', reason: 'closed' })
    expect(host.find('screen').props?.session).toBe('w1')
  })
  it('says no reason for a tab that only left the list, and shows it again when it is back', async () => {
    const { host, fake } = await start({ tabs: TABS })
    await openTab(host, 't1')
    const [tab] = fake.tabs.splice(0, 1)
    await host.emitObserved('browser::on-navigated', { session_id: 't2', url: 'https://iii.dev/' })
    await host.tick(150)
    expect(host.find('tab-closed').props?.title).toBe('This tab was closed')
    fake.tabs.unshift(tab)
    await host.emitObserved('browser::on-navigated', { session_id: 't2', url: 'https://iii.dev/' })
    await host.tick(150)
    expect(host.findAll({ testTag: 'tab-closed' })).toHaveLength(0)
    // One that the worker says has ended stays so.
    await host.emitObserved('browser::on-session-stopped', { session_id: 't1', reason: 'closed' })
    expect(host.find('tab-closed').props?.title).toBe('This tab was closed (by its page)')
  })

  it('stops listening while hidden and reads again when visible', async () => {
    const { host, fake } = await start({ tabs: TABS })
    await host.env({ visible: false })
    for (const t of LIFECYCLE) expect(subsOf(host, t)).toEqual([])
    fake.tabs.push({ session_id: 't4', url: 'https://later.example/', title: 'Later' })
    await host.env({ visible: true })
    for (const t of LIFECYCLE) expect(subsOf(host, t)).toEqual([EVERY_CALL])
    expect(callsOf(host, 'browser::sessions::list')).toHaveLength(2)
    expect(ids(host)).toContain('t4')
  })

  it('a failed read shows a panel with Retry; pull to refresh reads too', async () => {
    const fake = new FakeBrowser(TABS)
    fake.overrides['browser::sessions::list'] = () => {
      throw new Error('the browser worker is restarting')
    }
    const { host } = await start({ fake })
    expect(host.find('list-error').props).toMatchObject({
      variant: 'alert',
      headline: "Couldn't read the tabs",
      detail: 'the browser worker is restarting',
    })
    delete fake.overrides['browser::sessions::list']
    await host.press('list-retry')
    expect(exists(host, 'list-error')).toBe(false)
    expect(ids(host)).toHaveLength(3)
    await host.emit('tabs', 'refresh')
    expect(callsOf(host, 'browser::sessions::list')).toHaveLength(3)
    expect(host.find('tabs').props?.refreshing ?? false).toBe(false)
  })

  it('offline disables what calls the worker; back online reads again', async () => {
    const { host } = await start({ tabs: TABS })
    await host.env({ online: false })
    expect(host.find('new-tab').props?.enabled).toBe(false)
    await host.env({ online: true })
    await host.tick(0)
    expect(host.find('new-tab').props?.enabled ?? true).toBe(true)
    expect(callsOf(host, 'browser::sessions::list')).toHaveLength(2)
  })
})

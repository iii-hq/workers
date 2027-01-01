/** Browser profiles in the list and the grid of live tabs. */
import type { TestHost } from '@iii-dev/native-ui/testing'
import { expect, it } from 'vitest'
import { sessionsOf } from '../src/api'
import { callsOf, choose, eachApp, exists, FakeBrowser, openTab, rows, start } from './fake'

const work = { id: 'a1', name: 'Work' }
const tab = { session_id: 'a', url: 'https://a.test/', title: 'A', active: true, profile: work }
const startTab = 'browser::sessions::start'

function withProfiles() {
  const fake = new FakeBrowser([])
  fake.profiles = [work, { id: 'b2', name: 'Private' }]
  return fake
}

async function go(host: TestHost) {
  await host.type('new-tab-field', 'shop.acme.example')
  await host.submit('new-tab-field')
}

eachApp('browser profiles', ({ grid }) => {
  const name = (host: TestHost, id: string) =>
    grid ? host.findAll(`profile:${id}`)[0]?.props?.text : rows(host).find((r) => r.key === id)?.badge

  it('chooses a profile before going anywhere, then shows it before and after the list arrives', async () => {
    const { host } = await start({ fake: withProfiles(), ui: choose('New tab in "Work"') })
    await host.longPress('new-tab')
    const menu = host.menus.at(-1) as { actions: { label: string }[] }
    expect(menu.actions.map((a) => a.label)).toEqual([
      'New tab',
      'New incognito tab',
      'New tab in "Work"',
      'New tab in "Private"',
    ])
    expect(host.find('new-tab-profile').props?.text).toBe('Work')
    expect(callsOf(host, startTab)).toEqual([])
    await go(host)
    expect(callsOf(host, startTab)).toEqual([{ profile: 'a1', preview: false }])
    expect(name(host, 'n1')).toBe('Work')
    await host.tick(0)
    expect(name(host, 'n1')).toBe('Work')
  })

  it('keeps the choice when incognito is turned off again, including for a recent place', async () => {
    const fake = withProfiles()
    fake.tabs.push(tab)
    fake.visits = [{ url: 'https://shop.acme.example/', title: 'Shop', timestamp: 1 }]
    const { host } = await start({ fake, ui: choose('New tab in "Private"') })
    await host.press('browser-menu')
    await host.press('incognito')
    expect(exists(host, 'new-tab-profile')).toBe(false)
    await host.press('incognito')
    expect(host.find('new-tab-profile').props?.text).toBe('Private')
    await host.press('place')
    expect(callsOf(host, startTab)).toEqual([{ profile: 'b2', preview: false }])
  })

  it('never names a profile for an incognito tab', async () => {
    const { host } = await start({ fake: withProfiles(), ui: choose('New tab in "Work"') })
    await host.longPress('new-tab')
    await host.press('incognito')
    await go(host)
    expect(callsOf(host, startTab)).toEqual([{ incognito: true, preview: false }])
  })

  it('shows the profile of a new window before the next list arrives', async () => {
    const { host, fake } = await start({ tabs: [tab] })
    await openTab(host, 'a')
    fake.hold('browser::sessions::list')
    await host.emitObserved('browser::on-session-started', {
      session_id: 'b',
      opener: 'a',
      url: 'https://b.test/',
      by: 'person',
    })
    expect(host.find('screen').props?.session).toBe('b')
    expect(name(host, 'b')).toBe('Work')
  })

  it('opens a closed tab again in its own profile even after it left the list', async () => {
    const fake = withProfiles()
    fake.tabs.push(tab)
    const { host } = await start({ fake })
    await openTab(host, 'a')
    fake.tabs.length = 0
    await host.emitObserved('browser::on-session-stopped', { session_id: 'a', reason: 'crashed', timestamp: 1 })
    await host.tick(150)
    await host.press('open-again')
    expect(callsOf(host, startTab)).toEqual([{ profile: 'a1', preview: false }])
    expect(name(host, 'n1')).toBe('Work')
  })

  it('a press on + starts fresh in the default profile after cancelling', async () => {
    const { host } = await start({ fake: withProfiles(), ui: choose('New tab in "Work"') })
    await host.longPress('new-tab')
    await host.press('new-tab-cancel')
    await host.press('new-tab')
    expect(exists(host, 'new-tab-profile')).toBe(false)
    expect(callsOf(host, startTab)).toEqual([])
    await go(host)
    expect(callsOf(host, startTab)).toEqual([{ preview: false }])
    expect(name(host, 'n1')).toBeUndefined()
  })

  it.each([null, []])('keeps the same menu and field without other profiles (%j)', async (profiles) => {
    const fake = new FakeBrowser()
    fake.profiles = profiles
    const { host } = await start({ fake, ui: choose('New tab') })
    await host.press('browser-menu')
    const menu = host.menus.at(-1) as { actions: unknown[] }
    expect(menu.actions).toHaveLength(2)
    expect(exists(host, 'new-tab-profile')).toBe(false)
  })

  it('shows profiles on sleeping tabs, removed profiles and tabs waiting for a person', async () => {
    const { host } = await start({
      tabs: [
        { ...tab, active: false },
        { ...tab, session_id: 'b', profile: { id: 'gone' } },
        { ...tab, session_id: 'c', asks: 1 },
      ],
    })
    if (grid) {
      expect(name(host, 'a')).toBe('Work')
      expect(host.find('who:a').props?.text).toBe('Asleep')
    } else {
      expect(rows(host).find((r) => r.key === 'a')).toMatchObject({ kind: 3, icon: 'moon', badge: 'Work · asleep' })
    }
    expect(name(host, 'b')).toBe('Removed profile')
    expect(host.find('profile:c').props?.text).toBe('Work')
  })
})

it('takes no profile from a field of the wrong type', () => {
  const [tab] = sessionsOf([{ session_id: 'a', url: '', profile: 'Work' }])
  expect(tab).not.toHaveProperty('profile')
})

/** Browser profiles: a new tab in one of them, and the badge on a tab that is not in the default one. */
import { describe, expect, it } from 'vitest'
import { sessionsOf } from '../src/api'
import { callsOf, FakeBrowser, rows, start } from './fake'

const work = { id: 'a1', name: 'Work' }

function withProfiles() {
  const fake = new FakeBrowser([])
  fake.profiles = [work, { id: 'b2', name: 'Private' }]
  return fake
}

describe('browser profiles', () => {
  it('the new tab menu offers each profile, and the tab opens in the one picked', async () => {
    const { host } = await start({ fake: withProfiles(), ui: { actionMenu: () => 2 } })
    await host.longPress('new-tab')
    const menu = host.menus.at(-1) as { actions: { label: string }[] }
    expect(menu.actions.map((a) => a.label)).toEqual([
      'New tab',
      'New incognito tab',
      'New tab in "Work"',
      'New tab in "Private"',
    ])
    expect(callsOf(host, 'browser::sessions::start')).toEqual([{ profile: 'a1', preview: false }])
    // Before the worker's list catches up, and after.
    expect(rows(host).find((r) => r.key === 'n1')).toMatchObject({ kind: 3, badge: 'Work' })
    await host.tick(0)
    expect(rows(host).find((r) => r.key === 'n1')).toMatchObject({ kind: 3, badge: 'Work' })
  })

  it('shows the profile of a new window before the next list arrives', async () => {
    const { host, fake } = await start({
      tabs: [{ session_id: 'a', url: 'https://a.test/', title: 'A', active: true, profile: work }],
    })
    await host.itemPress('tabs', 'a')
    fake.overrides['browser::sessions::list'] = () => new Promise(() => {})
    await host.emitObserved('browser::on-session-started', {
      session_id: 'b',
      opener: 'a',
      url: 'https://b.test/',
      by: 'person',
    })
    expect(host.find('screen').props?.session).toBe('b')
    expect(rows(host).find((r) => r.key === 'b')).toMatchObject({ kind: 3, badge: 'Work' })
  })

  it('a press on + opens a tab in the default profile', async () => {
    const { host } = await start({ fake: withProfiles() })
    await host.press('new-tab')
    expect(callsOf(host, 'browser::sessions::start')).toEqual([{ preview: false }])
    expect(rows(host).find((r) => r.key === 'n1')).not.toHaveProperty('badge')
  })

  it('a worker without profiles has the menu of before', async () => {
    const { host } = await start({ tabs: [], ui: { actionMenu: () => -1 } })
    await host.press('browser-menu')
    const menu = host.menus.at(-1) as { actions: unknown[] }
    expect(menu.actions).toHaveLength(2)
  })

  it('a tab says that it sleeps and that its profile is gone', async () => {
    const { host } = await start({
      tabs: [
        { session_id: 'a', url: 'https://a.test/', title: 'A', active: false, profile: work },
        { session_id: 'b', url: 'https://b.test/', title: 'B', profile: { id: 'gone' } },
      ],
    })
    expect(
      rows(host)
        .slice(1)
        .map((r) => [r.kind, r.icon, r.badge]),
    ).toEqual([
      [3, 'moon', 'Work · asleep'],
      [3, 'globe', 'Removed profile'],
    ])
  })

  it('takes no profile from a field of the wrong type', () => {
    const [tab] = sessionsOf([{ session_id: 'a', url: '', profile: 'Work' }])
    expect(tab).not.toHaveProperty('profile')
  })
})

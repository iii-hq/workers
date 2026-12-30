/** Light and dark of a tab, from its page menu. */
import { describe, expect, it } from 'vitest'
import { callsOf, type FakeTab, start } from './fake'

type Menu = { title: string; subtitle?: string; actions: { label: string; hint?: string; checked?: boolean }[] }

/** Opens the page menu of `tab`, and picks the rows named. */
async function picking(tab: Partial<FakeTab>, ...labels: string[]) {
  const actionMenu = (args: unknown) => {
    const wanted = labels.shift()
    return (args as Menu).actions.findIndex((a) => a.label === wanted)
  }
  const { host } = await start({
    tabs: [{ session_id: 't1', url: 'https://example.com/', ...tab }],
    ui: { actionMenu },
  })
  await host.itemPress('tabs', 't1')
  await host.press('tab-menu')
  return { host, menus: host.menus as unknown as Menu[] }
}

describe('appearance', () => {
  it('is the tab’s own: the menu says which, and sets another', async () => {
    const { host, menus } = await picking({ appearance: 'dark' }, 'Appearance', 'Light')
    expect(menus[0].actions.find((a) => a.label === 'Appearance')?.hint).toBe('Dark')
    expect(menus[1].actions.map((a) => [a.label, a.checked])).toEqual([
      ['System', false],
      ['Light', false],
      ['Dark', true],
    ])
    expect(menus[1].subtitle).toContain('doesn’t follow')
    expect(callsOf(host, 'browser::appearance')).toEqual([{ session_id: 't1', appearance: 'light' }])
    await host.press('tab-menu')
    expect(menus[2].actions.find((a) => a.label === 'Appearance')?.hint).toBe('Light')
  })

  it('the checked one can be picked too: the tab may have another by now', async () => {
    const { host } = await picking({ appearance: 'system' }, 'Appearance', 'System')
    expect(callsOf(host, 'browser::appearance')).toEqual([{ session_id: 't1', appearance: 'system' }])
  })

  it('is not offered for a tab that names none, nor for a read-only one', async () => {
    for (const tab of [{}, { appearance: 'dark', read_only: true }]) {
      const { menus } = await picking(tab)
      expect(menus[0].actions.map((a) => a.label)).not.toContain('Appearance')
    }
  })
})

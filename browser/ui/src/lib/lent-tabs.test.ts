import { describe, expect, it, vi } from 'vitest'
import { type BrowserSessionInfo, sessionInfoSchema } from './browser'
import { lentTabs, tabLabel, tabMenu } from './lent-tabs'

const PNG = 'data:image/png;base64,aaaa'
const row = (id: string, more: Partial<BrowserSessionInfo> = {}): BrowserSessionInfo => ({
  session_id: id,
  url: `https://${id}.test/page`,
  headless: true,
  created_ms: 1,
  last_used_ms: 1,
  console_entries: 0,
  active: true,
  ...more,
})

describe('the tabs a panel shows for the browser', () => {
  it('names a tab by its title, its host, or as new', () => {
    expect(tabLabel({ title: '  Tours ', url: 'https://a.test/' })).toBe('Tours')
    expect(tabLabel({ url: 'https://a.test/x' })).toBe('a.test')
    expect(tabLabel({ url: 'about:blank' })).toBe('New tab')
  })

  it('keeps the order, and says nothing of a tab with nothing to say', () => {
    const [a, b] = lentTabs([row('a', { title: 'A', favicon: PNG }), row('b')])
    expect(a).toEqual({ id: 'a', title: 'A', icon: PNG, glyph: 'globe' })
    expect(b).toEqual({ id: 'b', title: 'b.test', glyph: 'globe' })
  })

  it('hands over no icon that would be loaded from the site', () => {
    for (const favicon of ['https://a.test/i.png', '//a.test/i.png', 'javascript:1', 'data:text/html,x'])
      expect(lentTabs([row('a', { favicon })])[0]).not.toHaveProperty('icon')
  })

  it('names an icon without a type as the picture it is', () => {
    const [tab] = lentTabs([row('a', { favicon: 'data:application/octet-stream;base64,aaaa' })])
    expect(tab?.icon).toBe('data:image/x-icon;base64,aaaa')
  })

  it('leaves markup in a title as the text it is', () => {
    expect(lentTabs([row('a', { title: '<b>hi</b>' })])[0]?.title).toBe('<b>hi</b>')
  })

  it('shows the hat for a private tab, whatever icon the site has', () => {
    const [tab] = lentTabs([row('a', { incognito: true, favicon: PNG })])
    expect(tab).toMatchObject({ glyph: 'private' })
    expect(tab).not.toHaveProperty('icon')
  })

  it('says who has a page, and first of all that it waits for you', () => {
    const at = (kind: 'agent' | 'asked' | 'person') => ({ holder: { kind } })
    const list = [
      row('agent', at('agent')),
      row('you', at('person')),
      row('asked', at('asked')),
      row('question', { ...at('agent'), asks: 1 }),
      row('handoff'),
      row('sleeps', { active: false }),
      row('loads'),
    ]
    const shown = lentTabs(list, new Set(['loads', 'handoff']), new Set(['handoff']))
    expect(shown.map((t) => [t.state, t.mark, t.hint])).toEqual([
      [undefined, 'agent', 'An agent works here'],
      [undefined, 'person', 'You have this page'],
      ['waiting', undefined, 'Waits for you'],
      ['waiting', 'agent', 'Waits for you'],
      ['waiting', undefined, 'Waits for you'],
      ['asleep', undefined, 'Asleep'],
      ['loading', undefined, undefined],
    ])
  })

  it('says whose tab it is when it is another chat\'s', () => {
    const list = [row('a'), row('b', { active: false })]
    const shown = lentTabs(list, undefined, undefined, (t) => (t.session_id === 'b' ? 'From Pears' : null))
    expect(shown.map((t) => t.hint)).toEqual([undefined, 'Asleep · From Pears'])
  })

  it('reads the rows of a worker that knows nothing of who has a page, or says more', () => {
    const old = sessionInfoSchema.parse(row('a'))
    expect(lentTabs([old])[0]).not.toHaveProperty('mark')
    const none = sessionInfoSchema.parse({ ...row('a'), holder: null, asks: 0 })
    expect(lentTabs([none])[0]).not.toHaveProperty('mark')
    const later = sessionInfoSchema.parse({ ...row('a'), holder: { kind: 'robot', since: 1 } })
    expect(lentTabs([later])[0]).not.toHaveProperty('mark')
  })
})

describe("a tab's right-click menu", () => {
  const list = [row('a'), row('b'), row('c', { url: 'about:blank' })]
  const open = (id: string) => {
    const does = { close: vi.fn(), copy: vi.fn() }
    const items = tabMenu(list, id, does)
    const run = (item: string) => items.find((i) => i.id === item)?.run()
    return { does, items, run }
  }

  it('has the close actions first, as in the IDE', () => {
    expect(open('b').items.map(({ label, separated }) => [label, !!separated])).toEqual([
      ['Close', false],
      ['Close others', false],
      ['Close to the right', false],
      ['Copy address', true],
    ])
  })

  it('closes the tab, the others, or those to its right', () => {
    const { does, run } = open('b')
    run('close')
    run('close-others')
    run('close-right')
    expect(does.close.mock.calls).toEqual([[['b']], [['a', 'c']], [['c']]])
  })

  it('copies the address, and offers nothing that has nothing to do', () => {
    const b = open('b')
    b.run('copy-address')
    expect(b.does.copy).toHaveBeenCalledWith('https://b.test/page')
    const off = open('c').items.filter((i) => i.disabled)
    expect(off.map((i) => i.id)).toEqual(['close-right', 'copy-address'])
  })

  it('has none for a tab that is gone', () => {
    expect(open('z').items).toEqual([])
  })
})

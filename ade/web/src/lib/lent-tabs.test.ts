import { expect, it } from 'vitest'
import type { LentTab, LentTabs } from '@/types/injectable-ui'
import {
  activeRowTab,
  looksTheSame,
  rowMove,
  rowTabs,
  wasLastTab,
} from './lent-tabs'

const lend = (
  tabs: (string | LentTab)[] | null,
  activeId: string | null = null,
): LentTabs => ({
  tabs:
    tabs?.map((tab) =>
      typeof tab === 'string' ? { id: tab, title: tab } : tab,
    ) ?? null,
  activeId,
  onSelect: () => {},
  onClose: async () => true,
})
const pages = [
  { id: 'ide', screen: 'ext:ide' },
  { id: 'web', screen: 'ext:browser' },
  { id: 'state', screen: 'ext:state' },
]
const lent = new Map([['web', lend(['a', 'b', 'c'], 'b')]])
const row = rowTabs(pages, lent)
const names = (tabs = row) => tabs.map((tab) => tab.lent?.id ?? tab.page)

it('puts the tabs a page lends in its place', () => {
  expect(names()).toEqual(['ide', 'a', 'b', 'c', 'state'])
  expect(new Set(row.map(({ key }) => key)).size).toBe(5)
})

it('keeps a way to a page that has nothing to lend, or not yet', () => {
  for (const tabs of [[], null])
    expect(names(rowTabs(pages, new Map([['web', lend(tabs)]])))).toEqual([
      'ide',
      'web',
      'state',
    ])
})

it('marks the tab the page in front shows', () => {
  expect(activeRowTab(row, 'web', lent)).toBe(row[2].key)
  expect(activeRowTab(row, 'ide', lent)).toBe('ide')
  // The page says none, or one that it doesn't lend.
  const lost = new Map([['web', lend(['a', 'b'], 'gone')]])
  const other = rowTabs(pages, lost)
  expect(activeRowTab(other, 'web', lost)).toBe(other[1].key)
})

it('moves a tab among those of its page', () => {
  expect(rowMove(row, 1, 2)).toEqual({
    page: 'web',
    lentId: 'a',
    beforeId: 'c',
  })
  expect(rowMove(row, 1, 3)).toEqual({
    page: 'web',
    lentId: 'a',
    beforeId: null,
  })
  expect(rowMove(row, 3, 1)).toEqual({
    page: 'web',
    lentId: 'c',
    beforeId: 'a',
  })
  expect(rowMove(row, 2, 2)).toBeNull()
})

it('moves a page with all it lends', () => {
  expect(rowMove(row, 1, 0)).toEqual({ page: 'web', from: 1, to: 0 })
  expect(rowMove(row, 0, 2)).toEqual({ page: 'ide', from: 0, to: 1 })
  expect(rowMove(row, 4, 3)).toEqual({ page: 'state', from: 2, to: 1 })
})

it('shows a website’s icon only as a picture, and its title as text', () => {
  const picture = 'data:image/png;base64,AAAA'
  const icon = (address: string) =>
    rowTabs(
      pages.slice(1, 2),
      new Map([['web', lend([{ id: 'a', title: 'A', icon: address }])]]),
    )[0].lent?.icon
  expect(icon(picture)).toBe(picture)
  for (const other of [
    'https://pears.example/icon.png',
    'data:text/html,<script>',
    'javascript:alert(1)',
    `${picture}${'A'.repeat(90_000)}`,
  ])
    expect(icon(other)).toBeUndefined()
  const [{ lent: long }] = rowTabs(
    pages.slice(1, 2),
    new Map([['web', lend([{ id: 'a', title: 'x'.repeat(5_000) }])]]),
  )
  expect(long?.title).toHaveLength(200)
})

it('shows a tab once, however often it is lent', () => {
  expect(
    names(rowTabs(pages, new Map([['web', lend(['a', 'a', 'b'])]]))),
  ).toEqual(['ide', 'a', 'b', 'state'])
})

it('knows the last tab, whether or not the page has said yet that it is gone', () => {
  expect(wasLastTab(lend(['a']), lend([]), 'a')).toBe(true)
  expect(wasLastTab(lend(['a']), lend(['a']), 'a')).toBe(true)
  expect(wasLastTab(lend(['a', 'b']), lend(['b']), 'a')).toBe(false)
  // An agent opened another one meanwhile.
  expect(wasLastTab(lend(['a']), lend(['new']), 'a')).toBe(false)
})

it('draws the row again only for what shows', () => {
  expect(looksTheSame(lend(['a', 'b'], 'a'), lend(['a', 'b'], 'a'))).toBe(true)
  const loading: LentTab = { id: 'a', title: 'a', state: 'loading' }
  for (const other of [
    lend(['a', 'b'], 'b'),
    lend(['a']),
    lend(null, 'a'),
    lend([loading, 'b'], 'a'),
    lend([{ id: 'a', title: 'a', unsaved: true }, 'b'], 'a'),
    lend([{ id: 'a', title: 'a', preview: true }, 'b'], 'a'),
    lend([{ id: 'a', title: 'a', detail: 'docs' }, 'b'], 'a'),
    lend([{ id: 'a', title: 'a', tone: 'added' }, 'b'], 'a'),
    { ...lend(['a', 'b'], 'a'), onKeep: () => {} },
    { ...lend(['a', 'b'], 'a'), onRename: () => {} },
    { ...lend(['a', 'b'], 'a'), menu: () => [] },
  ])
    expect(looksTheSame(lend(['a', 'b'], 'a'), other)).toBe(false)
})
